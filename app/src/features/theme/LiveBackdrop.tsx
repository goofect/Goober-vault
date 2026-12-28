// The picture or video a theme puts behind the window (REQ-WRK-66). It is drawn inside the
// backdrop layer, which never takes a click.

import { createEffect, createSignal, Match, on, onCleanup, onMount, Show, Switch } from "solid-js";
import { errorText, host } from "../../host";
import { holdStill } from "../../state/guards";
import { paused } from "./backdropMotion";
import "./liveBackdrop.css";

const TYPES: Readonly<Record<string, string>> = {
  mp4: "video/mp4", webm: "video/webm", gif: "image/gif", webp: "image/webp",
  png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg",
};
export const backdropType = (name: string): string => TYPES[name.slice(name.lastIndexOf(".") + 1).toLowerCase()] ?? "";

export function LiveBackdrop(props: { name: string; show: number }) {
  const [url, setUrl] = createSignal<string | null>(null);
  const [still, setStill] = createSignal(holdStill());
  const [hidden, setHidden] = createSignal(document.hidden);
  const stopped = () => paused() || still() || hidden();

  onMount(() => {
    const motion = window.matchMedia?.("(prefers-reduced-motion: reduce)");
    const look = () => setStill(holdStill());
    const seen = () => setHidden(document.hidden);
    // The guard is a root attribute, so a command that turns it over is seen here.
    const observer = new MutationObserver(look);
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-guard-motion"] });
    motion?.addEventListener?.("change", look);
    document.addEventListener("visibilitychange", seen);
    onCleanup(() => {
      observer.disconnect();
      motion?.removeEventListener?.("change", look);
      document.removeEventListener("visibilitychange", seen);
      document.documentElement.removeAttribute("data-backdrop");
      document.documentElement.style.removeProperty("--backdrop-cover");
    });
  });

  createEffect(on(() => props.name, (name) => {
    let made: string | null = null;
    let gone = false;
    setUrl(null);
    host.backdropRead(name).then(
      (bytes) => {
        if (gone) return;
        made = URL.createObjectURL(new Blob([bytes], { type: backdropType(name) }));
        setUrl(made);
      },
      (error: unknown) => console.error("Could not read the background:", errorText(error)),
    );
    onCleanup(() => {
      gone = true;
      if (made) URL.revokeObjectURL(made);
    });
  }));

  // The spaces turn see-through only once there is something to see behind them.
  createEffect(() => {
    const root = document.documentElement;
    root.toggleAttribute("data-backdrop", url() !== null);
    root.style.setProperty("--backdrop-cover", `${100 - props.show}%`);
  });

  return (
    <Show when={url()} keyed>
      {(source) => (
        <Switch fallback={<Picture source={source} stopped={stopped()} moving={/\.(gif|webp)$/i.test(props.name)} />}>
          <Match when={backdropType(props.name).startsWith("video/")}>
            <Video source={source} stopped={stopped()} />
          </Match>
        </Switch>
      )}
    </Show>
  );
}

function Video(props: { source: string; stopped: boolean }) {
  let video!: HTMLVideoElement;
  // Set as a property: an attribute added later does not mute, and a sound would not autoplay.
  onMount(() => { video.muted = true; });
  createEffect(() => {
    if (props.stopped) video.pause();
    // A system that will not start it leaves its first frame.
    else video.play()?.catch(() => undefined);
  });
  return <video ref={video} data-part="backdrop-media" src={props.source} muted loop playsinline preload="auto" />;
}

/** A moving picture cannot be paused, so while it is to hold still its first frame is drawn. */
function Picture(props: { source: string; stopped: boolean; moving: boolean }) {
  let canvas: HTMLCanvasElement | undefined;
  const frozen = () => props.moving && props.stopped;
  const draw = () => {
    const image = new Image();
    image.onload = () => {
      if (!canvas) return;
      canvas.width = image.naturalWidth;
      canvas.height = image.naturalHeight;
      canvas.getContext("2d")?.drawImage(image, 0, 0);
    };
    image.src = props.source;
  };
  return (
    <Show when={frozen()} fallback={<img data-part="backdrop-media" src={props.source} alt="" />}>
      <canvas data-part="backdrop-media" ref={(element) => { canvas = element; draw(); }} />
    </Show>
  );
}
