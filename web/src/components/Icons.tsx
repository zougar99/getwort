import type { SVGProps } from 'react';

type Props = SVGProps<SVGSVGElement> & { size?: number };

function Svg({ size = 18, children, ...rest }: Props) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.7}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
      {...rest}
    >
      {children}
    </svg>
  );
}

export const Plus = (p: Props) => (
  <Svg {...p}>
    <path d="M12 5v14M5 12h14" />
  </Svg>
);

export const Search = (p: Props) => (
  <Svg {...p}>
    <circle cx="11" cy="11" r="7" />
    <path d="m20 20-3.2-3.2" />
  </Svg>
);

export const Settings = (p: Props) => (
  <Svg {...p}>
    <circle cx="12" cy="12" r="3" />
    <path d="M19.4 15a1.7 1.7 0 0 0 .34 1.87l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.7 1.7 0 0 0-1.87-.34 1.7 1.7 0 0 0-1.03 1.56V21a2 2 0 1 1-4 0v-.09A1.7 1.7 0 0 0 8.9 19.3a1.7 1.7 0 0 0-1.87.34l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.7 1.7 0 0 0 4.7 15a1.7 1.7 0 0 0-1.56-1.03H3a2 2 0 1 1 0-4h.09A1.7 1.7 0 0 0 4.7 8.9a1.7 1.7 0 0 0-.34-1.87l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.7 1.7 0 0 0 9 4.7h.09A1.7 1.7 0 0 0 10.1 3.1V3a2 2 0 1 1 4 0v.09a1.7 1.7 0 0 0 1.03 1.56 1.7 1.7 0 0 0 1.87-.34l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.7 1.7 0 0 0 19.3 9v.09a1.7 1.7 0 0 0 1.56 1.03H21a2 2 0 1 1 0 4h-.09a1.7 1.7 0 0 0-1.51 1.03Z" />
  </Svg>
);

export const Pause = (p: Props) => (
  <Svg {...p}>
    <rect x="7" y="5" width="3.6" height="14" rx="1.2" fill="currentColor" stroke="none" />
    <rect x="13.4" y="5" width="3.6" height="14" rx="1.2" fill="currentColor" stroke="none" />
  </Svg>
);

export const Play = (p: Props) => (
  <Svg {...p}>
    <path d="M8 5.5v13l11-6.5Z" fill="currentColor" stroke="none" />
  </Svg>
);

export const X = (p: Props) => (
  <Svg {...p}>
    <path d="M6 6l12 12M18 6 6 18" />
  </Svg>
);

export const Check = (p: Props) => (
  <Svg {...p}>
    <path d="m5 13 4.5 4.5L19 7" />
  </Svg>
);

export const Alert = (p: Props) => (
  <Svg {...p}>
    <path d="M12 4 3 20h18L12 4Z" />
    <path d="M12 10v4.5M12 17.5v.01" />
  </Svg>
);

export const Folder = (p: Props) => (
  <Svg {...p}>
    <path d="M3 7.5A2.5 2.5 0 0 1 5.5 5h3.2a2 2 0 0 1 1.6.8l.9 1.2h7.3A2.5 2.5 0 0 1 21 9.5v8A2.5 2.5 0 0 1 18.5 20h-13A2.5 2.5 0 0 1 3 17.5Z" />
  </Svg>
);

export const FolderOpen = (p: Props) => (
  <Svg {...p}>
    <path d="M3 8V7a2 2 0 0 1 2-2h4l2 2.5h6A2 2 0 0 1 19 9.5V11" />
    <path d="M3 8h16.5a1.5 1.5 0 0 1 1.45 1.9l-1.7 7A2.5 2.5 0 0 1 16.8 19H5a2 2 0 0 1-2-2Z" />
  </Svg>
);

export const External = (p: Props) => (
  <Svg {...p}>
    <path d="M14 4h6v6" />
    <path d="m20 4-8.5 8.5" />
    <path d="M18 14v4.5A1.5 1.5 0 0 1 16.5 20h-11A1.5 1.5 0 0 1 4 18.5v-11A1.5 1.5 0 0 1 5.5 6H10" />
  </Svg>
);

export const Refresh = (p: Props) => (
  <Svg {...p}>
    <path d="M20 11a8 8 0 1 0-2.3 5.7" />
    <path d="M20 5v6h-6" />
  </Svg>
);

export const Trash = (p: Props) => (
  <Svg {...p}>
    <path d="M4 7h16M9 7V5.5A1.5 1.5 0 0 1 10.5 4h3A1.5 1.5 0 0 1 15 5.5V7" />
    <path d="M6.5 7 7.4 19a1.5 1.5 0 0 0 1.5 1.4h6.2a1.5 1.5 0 0 0 1.5-1.4L17.5 7" />
    <path d="M10 11v5.5M14 11v5.5" />
  </Svg>
);

export const Download = (p: Props) => (
  <Svg {...p}>
    <path d="M12 4v10" />
    <path d="m7.5 10 4.5 4.5L16.5 10" />
    <path d="M4 17.5V19a1.5 1.5 0 0 0 1.5 1.5h13A1.5 1.5 0 0 0 20 19v-1.5" />
  </Svg>
);

export const ChevronRight = (p: Props) => (
  <Svg {...p}>
    <path d="m9 5 7 7-7 7" />
  </Svg>
);

export const ChevronLeft = (p: Props) => (
  <Svg {...p}>
    <path d="m15 5-7 7 7 7" />
  </Svg>
);

export const ChevronDown = (p: Props) => (
  <Svg {...p}>
    <path d="m5 9 7 7 7-7" />
  </Svg>
);

export const Sliders = (p: Props) => (
  <Svg {...p}>
    <path d="M4 7h9M17 7h3M4 17h3M11 17h9" />
    <circle cx="15" cy="7" r="2.2" />
    <circle cx="9" cy="17" r="2.2" />
  </Svg>
);

export const Moon = (p: Props) => (
  <Svg {...p}>
    <path d="M20 14.5A8.5 8.5 0 0 1 9.5 4a8.5 8.5 0 1 0 10.5 10.5Z" />
  </Svg>
);

export const Sun = (p: Props) => (
  <Svg {...p}>
    <circle cx="12" cy="12" r="4" />
    <path d="M12 2v2M12 20v2M2 12h2M20 12h2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M19.1 4.9l-1.4 1.4M6.3 17.7l-1.4 1.4" />
  </Svg>
);

export const Link = (p: Props) => (
  <Svg {...p}>
    <path d="M10 13.5a3.5 3.5 0 0 0 5 0l3-3a3.54 3.54 0 0 0-5-5l-1.2 1.2" />
    <path d="M14 10.5a3.5 3.5 0 0 0-5 0l-3 3a3.54 3.54 0 0 0 5 5l1.2-1.2" />
  </Svg>
);

export const CornerDownLeft = (p: Props) => (
  <Svg {...p}>
    <path d="M20 5v6a3 3 0 0 1-3 3H5" />
    <path d="m9 10-4 4 4 4" />
  </Svg>
);

export const Command = (p: Props) => (
  <Svg {...p}>
    <path d="M9 6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3Z" />
  </Svg>
);

export const Zap = (p: Props) => (
  <Svg {...p}>
    <path d="M13 3 5 13.5h5.5L11 21l8-10.5h-5.5Z" />
  </Svg>
);

export const Globe = (p: Props) => (
  <Svg {...p}>
    <circle cx="12" cy="12" r="8.5" />
    <path d="M3.5 12h17M12 3.5c2.5 2.4 2.5 14.6 0 17M12 3.5c-2.5 2.4-2.5 14.6 0 17" />
  </Svg>
);

export const Clock = (p: Props) => (
  <Svg {...p}>
    <circle cx="12" cy="12" r="8.5" />
    <path d="M12 7.5V12l3 2" />
  </Svg>
);

export const HardDrive = (p: Props) => (
  <Svg {...p}>
    <path d="M4 13V8.5A2.5 2.5 0 0 1 6.5 6h11A2.5 2.5 0 0 1 20 8.5V13" />
    <path d="M4 13h16l-1.3 5.2a2 2 0 0 1-1.9 1.5H7.2a2 2 0 0 1-1.9-1.5L4 13Z" />
    <path d="M7.5 16.5h.01M11 16.5h.01" />
  </Svg>
);

export const Copy = (p: Props) => (
  <Svg {...p}>
    <rect x="9" y="9" width="11" height="11" rx="2" />
    <path d="M15 6.5V5a1.5 1.5 0 0 0-1.5-1.5h-8A1.5 1.5 0 0 0 4 5v8A1.5 1.5 0 0 0 5.5 14.5H7" />
  </Svg>
);

export const More = (p: Props) => (
  <Svg {...p}>
    <circle cx="5.5" cy="12" r="1.4" fill="currentColor" stroke="none" />
    <circle cx="12" cy="12" r="1.4" fill="currentColor" stroke="none" />
    <circle cx="18.5" cy="12" r="1.4" fill="currentColor" stroke="none" />
  </Svg>
);

export const Sort = (p: Props) => (
  <Svg {...p}>
    <path d="M4 7h12M4 12h8M4 17h5" />
    <path d="M18 9v10M15.5 16.5 18 19l2.5-2.5" />
  </Svg>
);

export const Server = (p: Props) => (
  <Svg {...p}>
    <rect x="4" y="4.5" width="16" height="6" rx="2" />
    <rect x="4" y="13.5" width="16" height="6" rx="2" />
    <path d="M8 7.5h.01M8 16.5h.01" />
  </Svg>
);

export const Archive = (p: Props) => (
  <Svg {...p}>
    <path d="M4 8.5V6a1.5 1.5 0 0 1 1.5-1.5h13A1.5 1.5 0 0 1 20 6v2.5" />
    <path d="M4 8.5h16V18a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 18Z" />
    <path d="M10 12h4M12 8.5v3" />
  </Svg>
);

export const Video = (p: Props) => (
  <Svg {...p}>
    <rect x="3" y="6" width="13" height="12" rx="2.5" />
    <path d="m16 12 5-3v9l-5-3Z" />
  </Svg>
);

export const Audio = (p: Props) => (
  <Svg {...p}>
    <path d="M9 17V6l10-2v11" />
    <circle cx="6.5" cy="17" r="2.5" />
    <circle cx="16.5" cy="15" r="2.5" />
  </Svg>
);

export const Image = (p: Props) => (
  <Svg {...p}>
    <rect x="3.5" y="4.5" width="17" height="15" rx="2.5" />
    <circle cx="9" cy="10" r="1.6" />
    <path d="m5 17 5-5 4 4 2.5-2.5 2.5 3" />
  </Svg>
);

export const Document = (p: Props) => (
  <Svg {...p}>
    <path d="M13 3.5H7A1.5 1.5 0 0 0 5.5 5v14A1.5 1.5 0 0 0 7 20.5h10a1.5 1.5 0 0 0 1.5-1.5V9Z" />
    <path d="M13 3.5V9h5M8.5 13h7M8.5 16.5h5" />
  </Svg>
);

export const Code = (p: Props) => (
  <Svg {...p}>
    <path d="m8.5 8-4 4 4 4M15.5 8l4 4-4 4M13.5 5l-3 14" />
  </Svg>
);

export const App = (p: Props) => (
  <Svg {...p}>
    <rect x="3.5" y="4.5" width="17" height="14" rx="2.5" />
    <path d="M3.5 9h17M8 21h8" />
  </Svg>
);

export const File = (p: Props) => (
  <Svg {...p}>
    <path d="M13 3.5H7A1.5 1.5 0 0 0 5.5 5v14A1.5 1.5 0 0 0 7 20.5h10a1.5 1.5 0 0 0 1.5-1.5V9Z" />
    <path d="M13 3.5V9h5" />
  </Svg>
);

export const Radar = (p: Props) => (
  <Svg {...p}>
    <circle cx="12" cy="12" r="9" />
    <circle cx="12" cy="12" r="5" />
    <circle cx="12" cy="12" r="1.4" />
    <path d="M12 12 19 6.5" />
  </Svg>
);

export const Dna = (p: Props) => (
  <Svg {...p}>
    <path d="M8 3c0 6 8 6 8 12M16 3c0 6-8 6-8 12" />
    <path d="M8 21c0-2 8-2 8-4M16 21c0-2-8-2-8-4" />
    <path d="M9.4 7h5.2M9.4 17h5.2" />
  </Svg>
);

export const Sparkle = (p: Props) => (
  <Svg {...p}>
    <path d="M12 3.5 13.7 9l5.5 1.7-5.5 1.7L12 18l-1.7-5.6L4.8 10.7 10.3 9Z" />
  </Svg>
);

export const Wifi = (p: Props) => (
  <Svg {...p}>
    <path d="M2.5 8.5a14 14 0 0 1 19 0M5.5 12a9.5 9.5 0 0 1 13 0M8.5 15.5a5 5 0 0 1 7 0" />
    <circle cx="12" cy="19" r="1.2" fill="currentColor" stroke="none" />
  </Svg>
);

export const Filter = (p: Props) => (
  <Svg {...p}>
    <path d="M4 6h16l-6 7.5V19l-4-2v-3.5Z" />
  </Svg>
);

export const Logo = ({ size = 28, ...rest }: Props) => (
  <svg width={size} height={size} viewBox="0 0 32 32" fill="none" aria-hidden="true" {...rest}>
    <defs>
      <linearGradient id="gw-logo" x1="4" y1="2" x2="28" y2="30" gradientUnits="userSpaceOnUse">
        <stop stopColor="var(--accent-bright, #a78bfa)" />
        <stop offset="1" stopColor="var(--accent, #7c3aed)" />
      </linearGradient>
    </defs>
    <rect x="2" y="2" width="28" height="28" rx="9" fill="url(#gw-logo)" opacity="0.16" />
    <rect x="2" y="2" width="28" height="28" rx="9" stroke="url(#gw-logo)" strokeWidth="1.2" opacity="0.7" />
    <g stroke="url(#gw-logo)" strokeWidth="1.8" strokeLinecap="round" opacity="0.45">
      <path d="M7 9.5h3.5M21.5 9.5H25" />
      <path d="M7 13.2h2.6M22.4 13.2H25" />
    </g>
    <path d="M16 8v8.6" stroke="url(#gw-logo)" strokeWidth="2.3" strokeLinecap="round" />
    <path d="m12 13 4 4 4-4" stroke="url(#gw-logo)" strokeWidth="2.3" strokeLinecap="round" strokeLinejoin="round" />
    <path d="M10.5 22.6h11" stroke="url(#gw-logo)" strokeWidth="2.3" strokeLinecap="round" opacity="0.55" />
  </svg>
);
