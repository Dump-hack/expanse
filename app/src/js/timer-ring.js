// Start at twelve o'clock without rotating the SVG gradient coordinates.
export function timerRingSvg(center, radius) {
  const top = center - radius;
  const bottom = center + radius;
  return `<svg class="timer-ring-svg" viewBox="0 0 ${center * 2} ${center * 2}" aria-hidden="true">
  <defs>
    <linearGradient id="timer-work-gradient" x1="0%" y1="100%" x2="100%" y2="0%">
      <stop offset="0%" style="stop-color:var(--work-ring-start)"/><stop offset="100%" style="stop-color:var(--work-ring-end)"/>
    </linearGradient>
    <linearGradient id="timer-break-gradient" x1="0%" x2="100%">
      <stop offset="0%" style="stop-color:var(--break-ring-start)"/><stop offset="100%" style="stop-color:var(--break-ring-end)"/>
    </linearGradient>
    <linearGradient id="timer-pause-gradient" x1="0%" x2="100%">
      <stop offset="0%" style="stop-color:var(--score-outer-start)"/><stop offset="100%" style="stop-color:var(--score-outer-end)"/>
    </linearGradient>
  </defs>
  <circle class="timer-ring-track" cx="${center}" cy="${center}" r="${radius}"/>
  <path class="timer-ring-progress" pathLength="100" d="M ${center} ${top} A ${radius} ${radius} 0 1 1 ${center} ${bottom} A ${radius} ${radius} 0 1 1 ${center} ${top}"/>
</svg>`;
}
