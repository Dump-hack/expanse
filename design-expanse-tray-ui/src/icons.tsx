import type { ReactNode } from "react";

type P = { size?: number; className?: string };

const base = (children: ReactNode, size = 20, className?: string, fill = false) => (
  <svg
    width={size}
    height={size}
    viewBox="0 0 24 24"
    className={className}
    fill={fill ? "currentColor" : "none"}
    stroke={fill ? "none" : "currentColor"}
    strokeWidth={2}
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    {children}
  </svg>
);

/** Expanse 标志：一只朝远方、朝上看的眼睛 */
export const LogoIcon = ({ size = 18, className }: P) => (
  <svg width={size} height={size} viewBox="0 0 24 24" className={className} aria-hidden="true">
    <path
      d="M1.8 13.2C4.4 8.3 8 5.8 12 5.8s7.6 2.5 10.2 7.4c-2.6 4.9-6.2 7.4-10.2 7.4S4.4 18.1 1.8 13.2z"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinejoin="round"
    />
    <circle cx="14.2" cy="11.6" r="3.6" fill="currentColor" />
    <circle cx="15.3" cy="10.5" r="1" fill="#000" fillOpacity=".35" />
    <path d="M17.5 2.2l.5 1.5 1.5.5-1.5.5-.5 1.5-.5-1.5-1.5-.5 1.5-.5z" fill="currentColor" />
  </svg>
);

/** 与 brand/logo-mono.svg 一致的单色托盘图标。 */
export const TrayIcon = () => (
  <svg width="18" height="18" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
    <path d="M3 9A5 5 0 0 1 13 9Z" />
    <rect x="1" y="10" width="14" height="2" rx="1" />
    <rect x="5" y="13.5" width="6" height="1.5" rx=".75" />
  </svg>
);

export const GearIcon = ({ size, className }: P) =>
  base(
    <>
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" />
    </>,
    size,
    className
  );

export const CalendarIcon = ({ size, className }: P) =>
  base(
    <>
      <rect x="3" y="4.5" width="18" height="16" rx="3" />
      <path d="M3 9.5h18M8 2.5v4M16 2.5v4" />
    </>,
    size,
    className
  );

export const ChevronL = ({ size, className }: P) => base(<path d="M15 5l-7 7 7 7" />, size, className);
export const ChevronR = ({ size, className }: P) => base(<path d="M9 5l7 7-7 7" />, size, className);
export const ArrowLeft = ({ size, className }: P) => base(<path d="M20 12H4m7-7-7 7 7 7" />, size, className);

export const BoltIcon = ({ size, className }: P) =>
  base(<path d="M13.5 2L4.5 13.5h6.2L9.8 22l9.2-12h-6.3z" />, size, className, true);

export const LeafIcon = ({ size, className }: P) =>
  base(
    <path d="M20.5 3.5c-8.5.2-15 3.8-15 11 0 1.5.4 2.6.9 3.5L3.5 21.5l1.5.5 2.9-2.9c.9.5 2 .9 3.6.9 7.200 0 9.600-6.500 9-16.500zM9 15c3-4 6-6 9-7.500C14 11 12 13 9 15z" />,
    size,
    className,
    true
  );

export const HourglassIcon = ({ size, className }: P) =>
  base(
    <>
      <path d="M6 2.5h12M6 21.5h12" />
      <path d="M7 2.5c0 5 3 6 5 9.500-2 3.500-5 4.500-5 9.500M17 2.500c0 5-3 6-5 9.500 2 3.500 5 4.500 5 9.500" />
    </>,
    size,
    className
  );

export const PauseIcon = ({ size, className }: P) =>
  base(
    <>
      <rect x="6" y="4.500" width="4" height="15" rx="1.200" />
      <rect x="14" y="4.500" width="4" height="15" rx="1.200" />
    </>,
    size,
    className,
    true
  );

export const PlayIcon = ({ size, className }: P) =>
  base(<path d="M7 4.500v15a1 1 0 0 0 1.500.9l12-7.500a1 1 0 0 0 0-1.700l-12-7.500A1 1 0 0 0 7 4.500z" />, size, className, true);

export const SkipIcon = ({ size, className }: P) =>
  base(
    <>
      <path d="M5 5v14l10-7z" />
      <rect x="17" y="5" width="2.600" height="14" rx="1.100" />
    </>,
    size,
    className,
    true
  );

export const TimerIcon = ({ size, className }: P) =>
  base(
    <>
      <circle cx="12" cy="13.500" r="8" />
      <path d="M12 9.500v4l2.500 1.500M9.500 2.500h5" />
    </>,
    size,
    className
  );

export const EyeIcon = ({ size, className }: P) =>
  base(
    <>
      <path d="M2 12.500C4.500 8 8 5.500 12 5.500s7.500 2.500 10 7c-2.500 4.500-6 7-10 7s-7.500-2.500-10-7z" />
      <circle cx="12" cy="12.500" r="3" />
    </>,
    size,
    className
  );

export const GlobeIcon = ({ size, className }: P) =>
  base(
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18" />
    </>,
    size,
    className
  );

export const GridIcon = ({ size, className }: P) =>
  base(
    <>
      <circle cx="7.500" cy="7.500" r="3" />
      <circle cx="16.500" cy="7.500" r="3" />
      <circle cx="7.500" cy="16.500" r="3" />
      <circle cx="16.500" cy="16.500" r="3" />
    </>,
    size,
    className,
    true
  );

export const SunIcon = ({ size, className }: P) =>
  base(
    <>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v2M12 20v2M4.900 4.900l1.400 1.400M17.700 17.700l1.400 1.400M2 12h2M20 12h2M4.900 19.100l1.400-1.400M17.700 6.300l1.400-1.400" />
    </>,
    size,
    className
  );

export const MoonIcon = ({ size, className }: P) =>
  base(<path d="M21 12.800A9 9 0 1 1 11.200 3a7 7 0 0 0 9.800 9.800z" />, size, className);

export const CheckIcon = ({ size, className }: P) => base(<path d="M4.500 12.500l5 5 10-11" />, size, className);

export const ArrowDown = ({ size, className }: P) =>
  base(<path d="M12 18L4.500 8h15z" />, size, className, true);
export const ArrowUp = ({ size, className }: P) =>
  base(<path d="M12 6l7.500 10h-15z" />, size, className, true);

export const WifiIcon = ({ size, className }: P) =>
  base(
    <>
      <path d="M2 9a15 15 0 0 1 20 0M5 12.500a10 10 0 0 1 14 0M8.500 16a5 5 0 0 1 7 0" />
      <circle cx="12" cy="19.500" r=".8" fill="currentColor" />
    </>,
    size,
    className
  );

export const BatteryIcon = ({ size = 22, className }: P) => (
  <svg width={size} height={size * 0.55} viewBox="0 0 26 14" className={className} aria-hidden="true">
    <rect x="1" y="1" width="21" height="12" rx="3.500" fill="none" stroke="currentColor" strokeOpacity=".6" strokeWidth="1.200" />
    <rect x="2.800" y="2.800" width="14" height="8.400" rx="1.800" fill="currentColor" />
    <rect x="23" y="4.500" width="2" height="5" rx="1" fill="currentColor" fillOpacity=".6" />
  </svg>
);

export const PowerIcon = ({ size, className }: P) => base(<path d="M12 3v9M6.400 6.600a8 8 0 1 0 11.200 0" />, size, className);
export const RefreshIcon = ({ size, className }: P) =>
  base(<path d="M20 11a8 8 0 0 0-14-4.500L4 9M4 4v5h5M4 13a8 8 0 0 0 14 4.500L20 15M20 20v-5h-5" />, size, className);
export const SlidersIcon = ({ size, className }: P) =>
  base(<path d="M4 7h10M18 7h2M4 17h2M10 17h10M14 4.500v5M6 14.500v5" />, size, className);
export const BellIcon = ({ size, className }: P) =>
  base(<path d="M6 17V11a6 6 0 1 1 12 0v6l1.500 2h-15zM10 21.500h4" />, size, className);
