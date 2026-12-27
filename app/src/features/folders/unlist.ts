// Takes a note out of a folder that lists it. The note's file is not touched.

import { errorText } from "../../host";
import { pagesApi } from "../../host/api/pages";
import { setState } from "../../state/vault";
import { adoptFolders } from "./noteFolders";

export async function unlist(path: string, folder: string): Promise<void> {
  try {
    adoptFolders(await pagesApi.noteFolderSet(path, folder, null));
    setState({ notice: `Removed from ${folder || "the top of the folder"}. The note itself is where it was.`, error: null });
  } catch (error) {
    setState({ error: errorText(error), notice: null });
  }
}
