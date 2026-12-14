import { For, Show } from "solid-js";
import type { LayoutPreview as LayoutPreviewValue, LayoutPreviewNode as LayoutPreviewNodeValue } from "./layoutPreview";

function LayoutPreviewNode(props: { node: LayoutPreviewNodeValue }) {
  return (
    <Show
      when={props.node.kind === "split" ? props.node : null}
      fallback={
        <Show
          when={props.node.kind === "tabs" ? props.node : null}
          fallback={<div class="layout-preview-unknown">Unsupported layout node</div>}
        >
          {(node) => (
            <div class="layout-preview-tabs" role="group" aria-label="Tab group">
              <For each={node().panels}>{(panel) => <div class="layout-preview-panel">{panel}</div>}</For>
              <Show when={node().panels.length === 0}>
                <div class="layout-preview-empty">Empty tab group</div>
              </Show>
            </div>
          )}
        </Show>
      }
    >
      {(node) => (
        <div
          class="layout-preview-split"
          data-direction={node().direction}
          role="group"
          aria-label={node().direction === "row" ? "Horizontal split" : "Vertical split"}
        >
          <For each={node().children}>{(child, index) => (
            <div class="layout-preview-child" style={{ "flex-grow": node().weights[index()] ?? 1 }}>
              <LayoutPreviewNode node={child} />
            </div>
          )}</For>
          <Show when={node().children.length === 0}>
            <div class="layout-preview-empty">Empty split</div>
          </Show>
        </div>
      )}
    </Show>
  );
}

export function LayoutPreviewView(props: { value: LayoutPreviewValue | null }) {
  return (
    <section class="layout-editor-preview" role="region" aria-label="Layout preview">
      <h3>Preview</h3>
      <Show when={props.value} fallback={<p>Preview appears when the draft is valid JSON.</p>}>
        {(value) => (
          <Show when={!value().error} fallback={<p>{value().error}</p>}>
            <For each={value().docks}>{(dock) => (
              <div class="layout-preview-dock" role="group" aria-label={`Dock: ${dock.side}`}>
                <h4>Dock: {dock.side}</h4>
                <LayoutPreviewNode node={dock.node} />
              </div>
            )}</For>
            <Show when={value().root} fallback={<p>Root layout is unavailable.</p>}>
              {(node) => <LayoutPreviewNode node={node()} />}
            </Show>
          </Show>
        )}
      </Show>
    </section>
  );
}
