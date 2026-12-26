/// <reference types="vite/client" />

import { useEffect } from "react";

// Keep the badges on the same origin. Core blocks inline data URLs.
import kamiru from "./Kamiru-Standard.svg?no-inline";
import kamirucho from "./KamiruCho-Standard.svg?no-inline";

export const serverName = document.documentElement.dataset.hostname || "";

export function Logo({ page }: { page: string }) {
  useEffect(() => {
    const brand = serverName ? "KamiruCho | " + serverName : "KamiruCho";
    document.title = brand + " · " + page;
  }, [page]);

  return (
    <strong className="brand">
      <img src={kamirucho} alt="" draggable={false} />
      <span className="brand-caption">
        KamiruCho
        {serverName && (
          <span className="brand-host" title={serverName}>
            <bdi>{serverName}</bdi>
          </span>
        )}
      </span>
    </strong>
  );
}

export function KamiruIcon() {
  return <img className="kamiru-icon" src={kamiru} alt="" draggable={false} />;
}
