import type { CSSProperties, ReactNode } from "react";

// A DEV label along the bottom of the logo in a development build, like the one on its menu bar
// icon, so it is easy to tell from an installed release. The styles are inline: a production
// build drops this file, but it would keep a rule in a CSS module.

const WRAPPER: CSSProperties = { position: "relative", display: "flex", flexShrink: 0 };

const LABEL: CSSProperties = {
  position: "absolute",
  left: -1,
  right: -1,
  bottom: -3,
  padding: "1.5px 0 1px",
  borderRadius: 3,
  background: "#ff9f0a",
  color: "#1d1d1f",
  fontSize: 7,
  fontWeight: 800,
  lineHeight: 1,
  textAlign: "center",
};

export function DevMark({ children }: { children: ReactNode }) {
  return (
    <span style={WRAPPER}>
      {children}
      <span style={LABEL} aria-hidden>
        DEV
      </span>
    </span>
  );
}
