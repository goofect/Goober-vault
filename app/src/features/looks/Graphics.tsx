// The two graphics a look can put on a note, as pictures for buttons. On the note they are drawn
// from the same shapes in tokens.css.

const CURL = "M3 45c9 14 27 12 33-3 5-13-7-19-11-9-4 12 12 21 25 11 12-9 12-27 3-27-10 0-7 20 8 19 14-1 17-20 29-23 5-1 8 1 9 5";

export const Burst = (props: { size?: number }) => (
  <span class="look-burst" style={{ width: `${props.size ?? 22}px`, height: `${props.size ?? 22}px` }} />
);

export const Curl = (props: { width?: number; stroke?: number }) => (
  <svg width={props.width ?? 28} viewBox="0 0 102 60" fill="none" stroke="currentColor" stroke-width={props.stroke ?? 5} stroke-linecap="round" aria-hidden="true">
    <path d={CURL} />
  </svg>
);
