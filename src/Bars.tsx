/** How much of a loud voice each bar shows. */
const SHAPE = [0.5, 0.85, 1, 0.7, 0.45];

/**
 * The bars that follow the voice while the microphone is on. They are flat at level 0. With
 * `wave` they shrink into circles that rise and fall one after another.
 */
export function Bars({ level, wave }: { level: number; wave?: boolean }) {
  return (
    <div className={wave ? "audio-bars wave" : "audio-bars"} aria-hidden="true">
      {SHAPE.map((part, i) => (
        <span
          key={i}
          style={{
            height: wave ? "4px" : `${5 + Math.min(1, level) * 18 * part}px`,
          }}
        />
      ))}
    </div>
  );
}
