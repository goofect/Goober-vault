import { createEffect, createSignal } from "solid-js";

const [appearanceVersion, setAppearanceVersion] = createSignal(0);

/** Subscribe within a component owner to remeasure CSS-sized virtual rows. */
export function onAppearanceChange(callback: () => void) {
  let seen = appearanceVersion();
  createEffect(() => {
    const current = appearanceVersion();
    if (current === seen) return;
    seen = current;
    callback();
  });
}

/** Notifies size-sensitive views after a root appearance attribute changes. */
export function notifyAppearanceChanged() {
  setAppearanceVersion((version) => version + 1);
}
