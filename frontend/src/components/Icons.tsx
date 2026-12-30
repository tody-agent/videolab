import type { SVGProps } from 'react';

type IconProps = SVGProps<SVGSVGElement>;

const base = (size = 16): SVGProps<SVGSVGElement> => ({
  width: size,
  height: size,
  viewBox: '0 0 24 24',
  fill: 'none',
  stroke: 'currentColor',
  strokeWidth: 1.6,
  strokeLinecap: 'round',
  strokeLinejoin: 'round',
  'aria-hidden': true,
});

export function SparklesIcon({ size = 16, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M12 3l1.9 5.3L19 10.2l-5.1 1.9L12 17.5l-1.9-5.4L5 10.2l5.1-1.9L12 3z" />
      <path d="M18.5 16.5l.7 2 2 .7-2 .7-.7 2-.7-2-2-.7 2-.7.7-2z" />
    </svg>
  );
}

export function PersonIcon({ size = 16, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <circle cx="12" cy="8" r="3.6" />
      <path d="M5 19.5c0-3.3 3.1-5.5 7-5.5s7 2.2 7 5.5" />
    </svg>
  );
}

export function BookIcon({ size = 16, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M4.5 19.2A2.2 2.2 0 0 1 6.7 17H19.5" />
      <path d="M6.7 3H19.5v18H6.7a2.2 2.2 0 0 1-2.2-2.2V5.2A2.2 2.2 0 0 1 6.7 3z" />
    </svg>
  );
}

export function SlidersIcon({ size = 16, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M4 6h10M18 6h2" />
      <circle cx="16" cy="6" r="2" />
      <path d="M4 12h4M12 12h8" />
      <circle cx="10" cy="12" r="2" />
      <path d="M4 18h12M20 18h0" />
      <circle cx="18" cy="18" r="2" />
    </svg>
  );
}

export function LinkIcon({ size = 16, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M10 13.5a4.5 4.5 0 0 0 6.4 0l2.6-2.6a4.5 4.5 0 0 0-6.4-6.4L11 6.1" />
      <path d="M14 10.5a4.5 4.5 0 0 0-6.4 0L5 13.1a4.5 4.5 0 0 0 6.4 6.4l1.6-1.6" />
    </svg>
  );
}

export function UploadIcon({ size = 15, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M12 15V4" />
      <path d="M7.5 8.5L12 4l4.5 4.5" />
      <path d="M4 17v1.5A1.5 1.5 0 0 0 5.5 20h13a1.5 1.5 0 0 0 1.5-1.5V17" />
    </svg>
  );
}

export function ClockIcon({ size = 15, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 7.5V12l3 2" />
    </svg>
  );
}

export function SunIcon({ size = 15, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2.8v2M12 19.2v2M4.8 4.8l1.4 1.4M17.8 17.8l1.4 1.4M2.8 12h2M19.2 12h2M4.8 19.2l1.4-1.4M17.8 6.2l1.4-1.4" />
    </svg>
  );
}

export function MoonIcon({ size = 15, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M20.2 14.5A8.2 8.2 0 1 1 9.5 3.8a6.4 6.4 0 0 0 10.7 10.7z" />
    </svg>
  );
}

export function CheckCircleIcon({ size = 15, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M8.5 12.2l2.3 2.3 4.8-4.8" />
    </svg>
  );
}

export function AlertIcon({ size = 15, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M12 4.2l8.2 14.6a1 1 0 0 1-.87 1.5H4.67a1 1 0 0 1-.87-1.5L12 4.2z" />
      <path d="M12 9.5v4.2" />
      <path d="M12 17h.01" />
    </svg>
  );
}

export function XCircleIcon({ size = 15, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M9.2 9.2l5.6 5.6M14.8 9.2l-5.6 5.6" />
    </svg>
  );
}

export function InfoIcon({ size = 15, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 11.2v4.8" />
      <path d="M12 8h.01" />
    </svg>
  );
}

export function XIcon({ size = 14, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M6.5 6.5l11 11M17.5 6.5l-11 11" />
    </svg>
  );
}

export function RefreshIcon({ size = 14, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M20 11a8 8 0 1 0-2.3 5.7" />
      <path d="M20 5v6h-6" />
    </svg>
  );
}

export function TrashIcon({ size = 14, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M4.5 7h15" />
      <path d="M9.5 7V4.8a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1V7" />
      <path d="M6.8 7l.8 12.1a1.5 1.5 0 0 0 1.5 1.4h5.8a1.5 1.5 0 0 0 1.5-1.4L17.2 7" />
    </svg>
  );
}

export function PlayIcon({ size = 14, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} fill="currentColor" stroke="none" {...props}>
      <path d="M7.5 5.6a.9.9 0 0 1 1.36-.77l10.2 6.4a.9.9 0 0 1 0 1.54l-10.2 6.4a.9.9 0 0 1-1.36-.77V5.6z" />
    </svg>
  );
}

export function EditIcon({ size = 14, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M4 20h4.2L19 9.2a2.1 2.1 0 0 0-3-3L5.2 17 4 20z" />
    </svg>
  );
}

export function DownloadIcon({ size = 15, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M12 4v11" />
      <path d="M7.5 10.5L12 15l4.5-4.5" />
      <path d="M4.5 19h15" />
    </svg>
  );
}

export function PlusIcon({ size = 15, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M12 5v14M5 12h14" />
    </svg>
  );
}

export function SearchIcon({ size = 14, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <circle cx="11" cy="11" r="6.5" />
      <path d="M16 16l4 4" />
    </svg>
  );
}

export function ArrowRightIcon({ size = 14, ...props }: IconProps & { size?: number }) {
  return (
    <svg {...base(size)} {...props}>
      <path d="M5 12h14" />
      <path d="M13 6l6 6-6 6" />
    </svg>
  );
}
