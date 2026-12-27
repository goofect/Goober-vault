import { errorText, host } from "../../host";
import { setState, state } from "../../state/vault";

/** Copies the open note's ID or URI under the vault's mapping (REQ-ONT-38), and shows it. */
export async function copyNoteName(part: "id" | "iri") {
  const path = state.current;
  if (!path) return;
  const label = part === "id" ? "note ID" : "note URI";
  const text = host.noteName(path).then((name) => {
    if (!name) throw new Error("the note is not indexed yet");
    return name[part];
  });
  try {
    await writeClipboard(text);
    setState("notice", `Copied the ${label}: ${await text}`);
  } catch (error) {
    setState("error", `The ${label} could not be copied: ${errorText(error)}`);
  }
}

/** WebKit only writes text that arrives later if the write starts inside the key press. */
function writeClipboard(text: Promise<string>) {
  if (typeof ClipboardItem === "function" && navigator.clipboard.write) {
    const blob = text.then((value) => new Blob([value], { type: "text/plain" }));
    return navigator.clipboard.write([new ClipboardItem({ "text/plain": blob })]);
  }
  return text.then((value) => navigator.clipboard.writeText(value));
}
