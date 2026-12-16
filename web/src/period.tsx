/** Shared calendar windows. Policy values are stored in hours at the API boundary. */
export const days = [1, 3, 7, 14];
export const defaultDays = 7;
export const dayLabel = (value: number) =>
  value === 1 ? "1 day" : value + " days";
export const validWindow = (hours: number) => days.includes(hours / 24);

export function Period({
  label,
  value,
  change,
  inherit,
  disabled,
  unit = 1,
}: {
  label: string;
  value: number;
  change: (next: number) => void;
  inherit?: string;
  disabled?: boolean;
  unit?: number;
}) {
  return (
    <select
      aria-label={label}
      value={value}
      disabled={disabled}
      onChange={(e) => change(Number(e.target.value))}
    >
      {inherit && <option value={0}>{inherit}</option>}
      {days.map((d) => (
        <option key={d} value={d * unit}>
          {dayLabel(d)}
        </option>
      ))}
    </select>
  );
}
