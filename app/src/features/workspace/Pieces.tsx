// The pieces of a layout with nothing to work in: words, a picture, a rule and a drawn shape
// (REQ-WRK-44). What each shows is written in the layout file.

import { createEffect, createSignal, lazy, on, Show, Suspense, type JSX } from "solid-js";
import { host, type LayoutLine, type LayoutMotion, type LayoutOrnament } from "../../host";
import { state } from "../../state/vault";
import { LAYOUT_EDITOR } from "../arrange/arrangeState";

const Moving = lazy(() => import("../motion/Moving"));

/** An image of the folder, found by name or path as a link in a note would find it. */
export function PicturePiece(props: { image: string; cover: boolean }) {
  const [found, setFound] = createSignal<{ url?: string; problem?: string }>({});
  let asked = 0;
  createEffect(on(() => [props.image, state.indexVersion] as const, ([image]) => {
    const current = ++asked;
    const name = image.trim();
    if (!name) {
      setFound({ problem: `Choose a picture in the ${LAYOUT_EDITOR}.` });
      return;
    }
    void (async () => {
      try {
        const resolved = await host.linkResolve(name);
        const url = resolved ? await host.assetUrl(resolved.path) : undefined;
        if (current === asked) setFound(url ? { url } : { problem: `No image called “${name}” in this folder.` });
      } catch (error: unknown) {
        if (current === asked) setFound({ problem: (error as { message?: string }).message ?? `Could not show ${name}.` });
      }
    })();
  }));
  return (
    <Show when={found().url} fallback={<p data-part="piece-problem">{found().problem}</p>}>
      {(url) => <img data-part="picture" data-cover={props.cover ? "" : undefined} src={url()} alt={props.image} />}
    </Show>
  );
}

export const LinePiece = (props: { line?: LayoutLine }) => (
  <div
    data-part="line"
    role="separator"
    style={{
      "--line-width": props.line?.width === undefined ? undefined : `${props.line.width}px`,
      "--line-style": props.line?.style,
      "--line-color": props.line?.color,
    }}
  ><span /></div>
);

export const OrnamentPiece = (props: { ornament: LayoutOrnament; color?: string }) => (
  <div data-part="ornament" data-ornament={props.ornament} aria-hidden="true" style={{ color: props.color }}><span /></div>
);

/** A piece of this kind with what the layout says of it, or nothing where the kind is another. */
export function drawPiece(kind: string, panel: Record<string, unknown>): JSX.Element {
  const motion = panel.motion as LayoutMotion | undefined;
  const text = typeof panel.text === "string" ? panel.text : "";
  // The words are not seen at rest before they come in.
  const says = () => motion ? <Suspense fallback={<span style={{ visibility: "hidden" }}>{text}</span>}><Moving motion={motion} text={text} /></Suspense> : text;
  const moves = (draw: () => JSX.Element) => motion ? <Suspense><Moving motion={motion} draw={draw} /></Suspense> : draw();
  switch (kind) {
    case "text": return <p data-part="text">{says()}</p>;
    case "heading": return <h2 data-part="heading">{says()}</h2>;
    case "picture": return moves(() => <PicturePiece image={typeof panel.image === "string" ? panel.image : ""} cover={panel.fit === "cover"} />);
    case "line": return moves(() => <LinePiece line={panel.line as LayoutLine | undefined} />);
    case "ornament": return moves(() => <OrnamentPiece ornament={panel.ornament as LayoutOrnament} color={typeof panel.color === "string" ? panel.color : undefined} />);
    default: return null;
  }
}
