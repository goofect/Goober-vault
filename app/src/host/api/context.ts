// Context slices (W5, D127). Not spread into `host`: no screen asks for a packet yet, and
// the entry bundle is at its budget. A screen that needs one imports `contextApi`.

import { read } from "../transport";
import type { ContextPacket, ContextRequest } from "../types";

export const contextApi = {
  /** `context.compile`: the read-only packet `notes context` prints, byte for byte.
   * A limit too small for the start note's header fails with `context_limit_too_small`. */
  contextCompile: (request: ContextRequest) => read<ContextPacket>("context_compile", { request }),
};
