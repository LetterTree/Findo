/** 验证分配条的纯规则。输入以相对区间起点的秒数表示。 */
import assert from 'node:assert/strict';
import test from 'node:test';
import { allocationIssue, allocationRailEnd, evenBoundaries, moveBoundary, roundedMinutes, segmentDurations } from '../src/domain/allocation.ts';

test('UI-01 均分分钟，末段保留真实余量，手柄数量为分段数减一', () => {
  const boundaries = evenBoundaries(601, 3);
  assert.equal(boundaries.length, 2);
  assert.deepEqual(segmentDurations(601, boundaries), [240, 240, 121]);
  assert.deepEqual(evenBoundaries(45, 1), []);
  assert.deepEqual(segmentDurations(45, []), [45]);
});

test('UI-02 活动末端增长时，已有分隔秒数和前段时长保持稳定', () => {
  const boundaries = Object.freeze([600, 1200]);
  assert.deepEqual(segmentDurations(1800, boundaries), [600, 600, 600]);
  assert.deepEqual(segmentDurations(2160, boundaries), [600, 600, 960]);
  assert.deepEqual(boundaries, [600, 1200]);
});

test('UI-02a 条形图按分钟格显示，历史余秒仍占有位置', () => {
  const boundaries = [240, 480];
  assert.deepEqual([601, 659, 660, 661].map((elapsed) => allocationRailEnd(elapsed, boundaries)), [660, 660, 660, 720]);
  const historical = [59];
  assert.deepEqual(segmentDurations(allocationRailEnd(60, historical), historical), [59, 1]);
});

test('UI-03 拖动按分钟吸附，并且不能形成零时长分段', () => {
  const boundaries = Object.freeze([120, 360]);
  assert.deepEqual(moveBoundary(boundaries, 0, 199, 601), [180, 360]);
  assert.deepEqual(moveBoundary(boundaries, 0, 800, 601), [300, 360]);
  assert.deepEqual(moveBoundary(boundaries, 1, -800, 601), [120, 180]);
  assert.deepEqual(moveBoundary(boundaries, 1, 800, 601), [120, 600]);
  assert.deepEqual(moveBoundary(boundaries, 1, 800, 600), [120, 540]);
  assert.deepEqual(boundaries, [120, 360]);
});

test('UI-04 分钟容量向上取整，余量仍以真实秒数保存', () => {
  assert.deepEqual([0, 1, 59, 60, 61, 120, 121].map(roundedMinutes), [0, 1, 1, 1, 2, 2, 3]);
  assert.equal(allocationIssue(0, 0, []), 'empty');
  assert.equal(allocationIssue(45, 2, [22]), 'too-many');
  const boundaries = evenBoundaries(61, 2);
  assert.deepEqual(boundaries, [60]);
  assert.deepEqual(moveBoundary(boundaries, 0, 1, 61), [60]);
  assert.deepEqual(segmentDurations(61, boundaries), [60, 1]);
  assert.deepEqual(segmentDurations(61, boundaries).map(roundedMinutes), [1, 1]);
  assert.equal(allocationIssue(61, 2, boundaries), undefined);
});

test('UI-05 合法旧分隔保留原秒数，超界或零时长需要重新分配', () => {
  assert.equal(allocationIssue(121, 0, []), undefined);
  assert.equal(allocationIssue(121, 3, [49, 92]), undefined);
  assert.equal(allocationIssue(121, 3, [49, 49]), 'invalid-boundaries');
  assert.equal(allocationIssue(121, 3, [60, 122]), 'invalid-boundaries');
  assert.equal(allocationIssue(121, 3, [60]), 'invalid-boundaries');
  assert.deepEqual(evenBoundaries(121, 3), [60, 120]);
});
