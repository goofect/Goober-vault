// The pieces of a layout with nothing to work in: words, a picture, a rule and a drawn shape
// (REQ-WRK-38). What each shows is written in the layout file.

import { createEffect, createSignal, on, Show } from "solid-js";
import { host, type LayoutLine, type LayoutOrnament } from "../../host";
import { state } from "../../state/vault";

export const TextPiece = (props: { text: string }) => <p class="layout-text">{props.text}</p>;

/** An image of the folder, found by name or path as a link in a note would find it. */
export function PicturePiece(props: { image: string; cover: boolean }) {
  const [found, setFound] = createSignal<{ url?: string; problem?: string }>({});
  let asked = 0;
  createEffect(on(() => [props.image, state.indexVersion] as const, ([image]) => {
    const current = ++asked;
    const name = image.trim();
    if (!name) {
      setFound({ problem: "Choose a picture in Arrange." });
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
    <Show when={found().url} fallback={<p class="layout-empty">{found().problem}</p>}>
      {(url) => <img class="layout-picture" data-cover={props.cover ? "" : undefined} src={url()} alt={props.image} />}
    </Show>
  );
}

export const LinePiece = (props: { line?: LayoutLine }) => (
  <div
    class="layout-line"
    role="separator"
    style={{
      "--line-width": props.line?.width === undefined ? undefined : `${props.line.width}px`,
      "--line-style": props.line?.style,
      "--line-color": props.line?.color,
    }}
  ><span /></div>
);

export const OrnamentPiece = (props: { ornament: LayoutOrnament; color?: string }) => (
  <div class="layout-ornament" data-ornament={props.ornament} aria-hidden="true" style={{ color: props.color }}><span /></div>
);
