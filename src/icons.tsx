import type { ReactNode } from "react";
function Icon({ size, children }: { size: number; children: ReactNode }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}
export const Mic = ({ size = 30 }: { size?: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
    <rect x="9" y="2.5" width="6" height="12" rx="3" fill="currentColor" />
    <path
      d="M5.5 11.5a6.5 6.5 0 0 0 13 0M12 18v3.2M8.5 21.2h7"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
    />
  </svg>
);
export const Stop = ({ size = 26 }: { size?: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
    <rect x="6" y="6" width="12" height="12" rx="2.5" fill="currentColor" />
  </svg>
);
export const Plus = ({ size = 14 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M12 5v14M5 12h14" />
  </Icon>
);
export const Close = ({ size = 14 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M6 6l12 12M18 6L6 18" />
  </Icon>
);
export const Back = ({ size = 14 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M15 5l-7 7 7 7" />
  </Icon>
);
export const Arrow = ({ size = 14 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M5 12h14M13 6l6 6-6 6" />
  </Icon>
);
export const Check = ({ size = 12 }: { size?: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
    <path
      d="M5 12.5l4.5 4.5L19 7.5"
      fill="none"
      stroke="currentColor"
      strokeWidth="3"
      strokeLinecap="round"
      strokeLinejoin="round"
    />
  </svg>
);
export const Search = ({ size = 15 }: { size?: number }) => (
  <Icon size={size}>
    <circle cx="11" cy="11" r="6.5" />
    <path d="M16 16l4.5 4.5" />
  </Icon>
);
export const Folder = ({ size = 18 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M3 7a2 2 0 0 1 2-2h4l2 2.5h8a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
  </Icon>
);
export const Waves = ({ size = 18 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M3 10v4M7.5 6v12M12 3v18M16.5 7v10M21 9v6" />
  </Icon>
);
export const Book = ({ size = 18 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M12 6C9 4 5 4 2 5v14c3-1 7-1 10 1 3-2 7-2 10-1V5c-3-1-7-1-10 1v14" />
  </Icon>
);
export const Clock = ({ size = 18 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M3 11a9 9 0 1 1 2 7M3 5v6h6M12 7v5l4 2" />
  </Icon>
);
export const Sliders = ({ size = 18 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M4 6h5m4 0h7M4 12h10m4 0h2M4 18h2m4 0h10M9 4v4M18 10v4M6 16v4" />
  </Icon>
);
export const Pointer = ({ size = 18 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M4 4l6.5 16 2.3-6.7L19.5 11z" />
  </Icon>
);
export const Up = ({ size = 16 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M12 19V5M6 11l6-6 6 6" />
  </Icon>
);
export const Lock = ({ size = 15 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 0 1 7 0v3" />
  </Icon>
);
export const Spinner = ({ size = 14 }: { size?: number }) => (
  <svg
    className="spinner"
    width={size}
    height={size}
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="3"
    strokeLinecap="round"
    aria-hidden="true"
  >
    <path d="M12 3a9 9 0 1 1-9 9" />
  </svg>
);
export const MicOff = ({ size = 18 }: { size?: number }) => (
  <Icon size={size}>
    <path d="M9 5.5a3 3 0 0 1 6 0v5M9 9.5v2a3 3 0 0 0 4.5 2.6M5.5 11.5a6.5 6.5 0 0 0 10.6 5M12 18v3.2M8.5 21.2h7M4 3l16 17" />
  </Icon>
);
