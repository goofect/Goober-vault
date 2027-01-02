import { createResource } from "solid-js";
import { errorText } from "../../host";
import { state } from "../../state/vault";

/** The links of a note, read again whenever the index changes. `read` is undefined until the
 *  answer for this note is in. */
export function linksOf<Link>(path: () => string, load: (path: string) => Promise<Link[]>) {
  type Read = { path: string; found: Link[]; problem: string | null };
  const [links, { refetch }] = createResource(
    () => [path(), state.indexVersion] as const,
    async ([path]): Promise<Read> => {
      try {
        return { path, found: await load(path), problem: null };
      } catch (error) {
        return { path, found: [], problem: `Could not read the links: ${errorText(error)}` };
      }
    },
    { initialValue: null as Read | null },
  );
  // `.latest` never suspends, so what is on the page stays there while the links are read.
  const read = () => (links.latest?.path === path() ? links.latest : undefined);
  return { read, refetch };
}
