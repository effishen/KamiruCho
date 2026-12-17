/// <reference types="vite/client" />

// Keep the badges on the same origin. Core blocks inline data URLs.
import kamiru from "./Kamiru-Standard.svg?no-inline";
import kamirucho from "./KamiruCho-Standard.svg?no-inline";

export function Logo() {
  return (
    <strong className="brand">
      <img src={kamirucho} alt="" draggable={false} />
      KamiruCho
    </strong>
  );
}

export function KamiruIcon() {
  return <img className="kamiru-icon" src={kamiru} alt="" draggable={false} />;
}
