import { useId } from "react";

type Props = {
  score: number;
  outer: number;
  inner: number;
  enough: boolean;
  compact?: boolean;
};

function point(radius: number, degrees: number) {
  const angle = (degrees * Math.PI) / 180;
  return [140 + radius * Math.cos(angle), 130 + radius * Math.sin(angle)];
}

function arc(radius: number) {
  return `M ${point(radius, 160).join(" ")} A ${radius} ${radius} 0 1 1 ${point(radius, 380).join(" ")}`;
}

const outerArc = arc(92);
const innerArc = arc(66);
const dots = [
  { radius: 108, count: 30, size: 2.6, opacity: 0.55 },
  { radius: 117, count: 34, size: 2.1, opacity: 0.42 },
  { radius: 126, count: 38, size: 1.6, opacity: 0.3 },
  { radius: 135, count: 42, size: 1.1, opacity: 0.2 },
].flatMap(({ radius, count, size, opacity }) =>
  Array.from({ length: count }, (_, i) => {
    const fraction = i / (count - 1);
    const [x, y] = point(radius, 160 + fraction * 220);
    return { x, y, size, opacity, fraction };
  }),
);

export function ScoreArcs({ score, outer, inner, enough, compact = false }: Props) {
  const id = useId();
  const amber = `${id}-amber`;
  const teal = `${id}-teal`;

  return (
    <span className={`gauge${enough ? "" : " off"}${compact ? " gauge--compact" : ""}`}>
      <svg viewBox={compact ? "39 29 202 143" : "0 0 280 176"} aria-hidden="true">
        <defs>
          <linearGradient id={amber} x1="0%" y1="0%" x2="100%" y2="0%">
            <stop offset="0" stopColor="#b58b1b" />
            <stop offset="1" stopColor="#f1d170" />
          </linearGradient>
          <linearGradient id={teal} x1="0%" y1="0%" x2="100%" y2="0%">
            <stop offset="0" stopColor="#1fb5a5" />
            <stop offset="1" stopColor="#8be9f5" />
          </linearGradient>
        </defs>
        {!compact && dots.map(({ x, y, size, opacity, fraction }, i) => {
          const lit = enough && fraction <= score / 100;
          return <circle key={i} cx={x} cy={y} r={size} fill={lit ? "#f1d170" : "#fff"} fillOpacity={lit ? opacity + 0.2 : opacity * 0.45} />;
        })}
        <path className="g-track amber" d={outerArc} pathLength={100} />
        {enough && outer > 0 && <path className="g-bar" d={outerArc} pathLength={100} stroke={`url(#${amber})`} strokeDasharray={`${outer} 100`} />}
        <path className="g-track teal" d={innerArc} pathLength={100} />
        {enough && inner > 0 && <path className="g-bar" d={innerArc} pathLength={100} stroke={`url(#${teal})`} strokeDasharray={`${inner} 100`} />}
      </svg>
      <span className="g-num">{enough ? score : <span className="dashes" aria-label="暂无评分"><i /><i /></span>}</span>
    </span>
  );
}
