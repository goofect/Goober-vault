// The line of another note that holds a link, read when its row is on screen (REQ-VUE-27).

import { createResource } from "solid-js";
import { host } from "../../host";
import { Marked } from "../search/Marked";
import { linkWords, plainLine, startNear } from "../search/plainLine";

export function LinkLine(props: { read: (path: string) => Promise<string[]>; source: string; line: number; target: string }) {
  const [text] = createResource(
    () => [props.source, props.line, props.read] as const,
    async ([source, line, read]) => (await read(source))[line - 1] ?? "",
    { initialValue: "" },
  );
  const words = () => linkWords(props.target);
  return (
    <span class="backlink-text">
      <Marked text={startNear(plainLine(text.latest), words())} words={[words()]} />
    </span>
  );
}

/** Each note's lines, read once for as long as the index is unchanged. */
export function lineReader(): (path: string) => Promise<string[]> {
  const read = new Map<string, Promise<string[]>>();
  return (path) => {
    let lines = read.get(path);
    if (!lines) {
      lines = Promise.resolve()
        .then(() => host.noteRead(path))
        .then((note) => note.text.split(/\r\n|\r|\n/))
        // A note that cannot be read still has its name and line numbers on the row.
        .catch(() => []);
      read.set(path, lines);
    }
    return lines;
  };
}
