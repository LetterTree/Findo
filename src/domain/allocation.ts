// 分配领域纯函数。负责分钟容量及整秒边界，不依赖界面、时钟或宿主。

export const secondsPerMinute = 60;
type AllocationIssue = 'empty' | 'too-many' | 'invalid-boundaries';

/** 正时长不足一整分钟时向上取整。 */
export function roundedMinutes(seconds: number): number {
  return Math.max(0, Math.ceil(seconds / secondsPerMinute));
}

/** 均分可用的分钟，真实区间最后不足一分钟的部分留在末段。 */
export function evenBoundaries(totalSeconds: number, segmentCount: number): number[] {
  const minutes = roundedMinutes(totalSeconds);
  if (segmentCount <= 1 || segmentCount > minutes) return [];
  const quotient = Math.floor(minutes / segmentCount);
  const remainder = minutes % segmentCount;
  return Array.from({ length: segmentCount - 1 }, (_, index) => {
    const count = index + 1;
    return (count * quotient + Math.min(count, remainder)) * secondsPerMinute;
  });
}

/** 正式提交前校验可选项上限和实际分段，旧草稿本身仍可打开。 */
export function allocationIssue(totalSeconds: number, segmentCount: number, boundaries: readonly number[]): AllocationIssue | undefined {
  if (!Number.isInteger(totalSeconds) || totalSeconds <= 0) return 'empty';
  if (segmentCount > roundedMinutes(totalSeconds)) return 'too-many';
  if (boundaries.length !== Math.max(0, segmentCount - 1) || boundaries.some((edge, index) =>
    !Number.isInteger(edge) || edge <= (boundaries[index - 1] ?? 0) || edge >= totalSeconds,
  )) return 'invalid-boundaries';
}

/** 用分钟说明无法保存的原因。 */
export function allocationIssueText(issue: AllocationIssue, totalSeconds: number): string {
  if (issue === 'empty') return '有计时时长后才能分配。';
  if (issue === 'too-many') return `这段时间最多可分配给 ${roundedMinutes(totalSeconds)} 个项目。请先移除部分项目。`;
  return '有分段超出区间或没有时长。';
}

/** 将内部边界与当前两端合并，推导每段的整秒时长。 */
export function segmentDurations(totalSeconds: number, boundaries: readonly number[]): number[] {
  return [...boundaries, totalSeconds].map((edge, index) => edge - (boundaries[index - 1] ?? 0));
}

/** 对齐轨道末端到分钟刻度，历史草稿的分隔仍按原位展示。 */
export function allocationRailEnd(totalSeconds: number, boundaries: readonly number[]): number {
  return Math.max(1, roundedMinutes(Math.max(totalSeconds, ...boundaries))) * secondsPerMinute;
}

/** 返回左右邻边之间可用的分钟刻度。 */
export function boundaryRange(boundaries: readonly number[], index: number, totalSeconds: number) {
  const lower = (Math.floor((boundaries[index - 1] ?? 0) / secondsPerMinute) + 1) * secondsPerMinute;
  const upper = (roundedMinutes(Math.min(boundaries[index + 1] ?? totalSeconds, totalSeconds)) - 1) * secondsPerMinute;
  if (upper >= lower) return { lower, upper };
}

/** 按目标位置移动一个边界，吸附后限制在两个相邻边界内。 */
export function moveBoundary(
  boundaries: readonly number[], index: number, candidateSeconds: number, totalSeconds: number,
): number[] {
  const result = [...boundaries];
  if (index < 0 || index >= result.length || !Number.isFinite(candidateSeconds)) return result;
  const range = boundaryRange(boundaries, index, totalSeconds);
  if (!range) return result;
  // 只命中邻边之间的分钟刻度，避免拖出没有实际时长的分段。
  const snapped = Math.round(candidateSeconds / secondsPerMinute) * secondsPerMinute;
  result[index] = Math.max(range.lower, Math.min(range.upper, snapped));
  return result;
}

/** 按各段秒数恢复内部边界。 */
export function boundariesFromDurations(durations: readonly number[]): number[] {
  let offset = 0;
  return durations.slice(0, -1).map((duration) => {
    offset += duration;
    return offset;
  });
}
