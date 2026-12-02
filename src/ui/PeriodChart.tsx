// 分段柱图的展示层。今日与统计日视图提供各自的分配和配色。
import { useId, useState } from 'react';
import { roundedMinutes, secondsPerMinute } from '../domain/allocation';
import { clockAt, duration, Empty, InlineError } from './shared';

export interface PeriodChartPart {
  id: string;
  label: string;
  color: string;
  seconds: number;
  kind?: 'task' | 'rest' | 'unallocated';
}

export interface PeriodChartPeriod {
  id: string;
  startedAt: number;
  endedAt: number;
  parts: PeriodChartPart[];
}

/** 按确认区间顺序画等宽堆叠柱，柱高和明细合计用传入的实际秒数。 */
export function PeriodChart({ periods, emptyText, error = '' }: {
  periods?: PeriodChartPeriod[]; emptyText: string; error?: string;
}) {
  const [selectedId, setSelectedId] = useState<string>();
  const descriptionPrefix = useId();
  const columns = periods?.map((period) => ({ ...period, seconds: period.parts.reduce((sum, part) => sum + part.seconds, 0) }));
  const selected = columns?.find((period) => period.id === selectedId) ?? columns?.[0];
  if (!selected) return error ? <InlineError text={error} /> : <Empty>{periods ? emptyText : '正在读取时间记录…'}</Empty>;

  const longest = columns?.reduce((highest, period) => Math.max(highest, period.seconds), 0) ?? 0;
  const step = (Math.ceil(roundedMinutes(longest) / 3) || 1) * secondsPerMinute;
  const maximum = step * 3;
  return <>
    <InlineError text={error} />
    <div className="today-chart">
      <div className="today-chart-scale" aria-hidden="true">
        {[maximum, step * 2, step, 0].map((seconds) => <span key={seconds}>{duration(seconds)}</span>)}
      </div>
      <ol className="today-chart-columns" aria-label="已确认区间，按时间顺序排列">
        {columns?.map((period, index) => <PeriodColumn key={period.id} period={period} position={index + 1}
          maximum={maximum} isSelected={period.id === selected.id} descriptionId={`${descriptionPrefix}-${index}`}
          onSelect={() => setSelectedId(period.id)} />)}
      </ol>
    </div>
    <div className="today-period-detail">
      <p><strong>{clockAt(selected.startedAt)}–{clockAt(selected.endedAt)}</strong><span>{duration(selected.seconds)}</span></p>
      <ul className="legend" aria-label="所选区间的分配">
        {selected.parts.map(({ id, color, label, seconds }) => <li key={id}>
          <i style={{ background: color }} aria-hidden="true" />{label}<b>{duration(seconds)}</b>
        </li>)}
      </ul>
    </div>
  </>;
}

/** 每个区间共用鼠标和键盘选中交互，并暴露同一份分配明细。 */
function PeriodColumn({ period, position, maximum, isSelected, descriptionId, onSelect }: {
  period: PeriodChartPeriod & { seconds: number }; position: number; maximum: number;
  isSelected: boolean; descriptionId: string; onSelect: () => void;
}) {
  const { startedAt, endedAt, parts, seconds } = period;
  return <li>
    <button type="button" className="today-period-stack" data-selected={isSelected || undefined} style={{ height: `${seconds / maximum * 100}%` }}
      aria-label={`区间 ${position}，${clockAt(startedAt)} 至 ${clockAt(endedAt)}，${duration(seconds)}`}
      aria-describedby={descriptionId} onFocus={onSelect} onPointerEnter={onSelect} onClick={onSelect}>
      {parts.map(({ id, kind, label, color, seconds: partSeconds }) => <span key={id} className="today-period-part"
        data-kind={kind} style={{ background: color, flex: partSeconds }} aria-hidden="true" title={`${label} · ${duration(partSeconds)}`} />)}
    </button>
    <span id={descriptionId} hidden>{parts.map(({ label, seconds: partSeconds }) => `${label} ${duration(partSeconds)}`).join('，')}</span>
  </li>;
}
