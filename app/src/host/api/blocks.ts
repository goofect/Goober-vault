// Line endings, portable blocks and block moves.

import { invoke } from "@tauri-apps/api/core";
import { read } from "../transport";
import type { BlockMoveDestination, BlockMoveFinish, BlockMovePlanSummary, BlockMoveReport, BlockRef, IncompleteBlockMove, PortableEdit, Revision, SaveOutcome } from "../types";

export const blocksApi = {
  noteNormalizeLineEndings: (path: string, base: Revision) =>
    invoke<SaveOutcome>("note_normalize_line_endings", { path, base }),
  blockMakePortable: (path: string, base: Revision, blockId: string) =>
    invoke<PortableEdit>("block_make_portable", { path, base, blockId }),
  blockMovePlan: (
    source: BlockRef,
    destination: BlockMoveDestination,
    expectedSource: Revision,
    expectedDestination: Revision,
  ) => read<BlockMovePlanSummary>("block_move_plan", {
    source,
    destination,
    expectedSource,
    expectedDestination,
  }),
  blockMoveCommit: (moveId: string) => invoke<BlockMoveReport>("block_move_commit", { moveId }),
  blockMovesIncomplete: () => read<IncompleteBlockMove[]>("block_moves_incomplete"),
  blockMoveResume: (moveId: string) => invoke<BlockMoveReport>("block_move_resume", { moveId }),
  /** `confirmed` maps each changed note the person accepted to the hash it was shown with. */
  blockMoveFinish: (moveId: string, confirmed: Record<string, string>) =>
    invoke<BlockMoveFinish>("block_move_finish", { moveId, confirmed }),
  blockMoveDismiss: (moveId: string) => invoke<void>("block_move_dismiss", { moveId }),
};
