// Obsidian `.canvas` import (REQ-COL-04). The picked file is only read; the core parses it and
// saves a new canvas view, never replacing one.

import { errorText, host } from "../../host";
import { canvasApi } from "../../host/api/canvas";
import { setState, state } from "../../state/vault";

export async function importObsidianCanvas(): Promise<void> {
  if (!state.info) return;
  try {
    const picked = await host.pickFile("Obsidian canvas", ["canvas"]);
    if (!picked) return;
    const document = await canvasApi.canvasImport(picked);
    setState({
      error: null,
      notice: `Imported "${document.view.name}" as the canvas view ${document.view.id}. To show it, add a canvas panel for that view in the layout editor.`,
    });
  } catch (error: unknown) {
    setState("error", `The canvas could not be imported: ${errorText(error)}`);
  }
}
