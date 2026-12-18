/** How much of a loud voice each bar shows. */
const SHAPE = [0.5, 0.85, 1, 0.7, 0.45];

/** The bars that follow the voice while the microphone is on. They are flat at level 0. */
export function Bars({ level }: { level: number }) {
  return (
    <div className="audio-bars" aria-hidden="true">
      {SHAPE.map((part, i) => (
        <span
          key={i}
          style={{ height: `${5 + Math.min(1, level) * 18 * part}px` }}
        />
      ))}
    </div>
  );
}
