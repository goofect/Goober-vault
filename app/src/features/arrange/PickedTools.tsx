// The buttons for the floating pieces that are picked (REQ-WRK-48). A picture each, named on hover
// and on focus, with the key that does the same.

import { For, Show } from "solid-js";
import {
  AlignBottomIcon, AlignCentreIcon, AlignLeftIcon, AlignMiddleIcon, AlignRightIcon, AlignTopIcon, BringToFrontIcon, DuplicateIcon, GroupIcon,
  HiddenIcon, LockIcon, SendToBackIcon, ShownIcon, SpaceAcrossIcon, SpaceDownIcon, TrashIcon, UngroupIcon, UnlockIcon,
} from "../icons";
import { IconButton } from "../icons/IconButton";
import type { Align, Order } from "./groups";

const ALIGNS = [
  ["left", "Line up left sides", AlignLeftIcon], ["centre", "Line up centres", AlignCentreIcon], ["right", "Line up right sides", AlignRightIcon],
  ["top", "Line up tops", AlignTopIcon], ["middle", "Line up middles", AlignMiddleIcon], ["bottom", "Line up bottoms", AlignBottomIcon],
] as const;

export function PickedTools(props: {
  /** How many things are picked, a group counting as one. */
  units: number;
  canGroup: boolean;
  canUngroup: boolean;
  /** All that is picked is locked, or hidden. */
  locked: boolean;
  hidden: boolean;
  lock: () => void;
  hide: () => void;
  align: (how: Align) => void;
  spaceOut: (along: "across" | "down") => void;
  group: () => void;
  ungroup: () => void;
  order: (to: Order) => void;
  duplicate: () => void;
  remove: () => void;
}) {
  const mod = /Mac|iPhone|iPad/.test(navigator.platform) ? "⌘" : "Ctrl+";
  return (
    <div class="arrange-tools" role="toolbar" aria-label="Picked pieces">
      <div role="group" aria-label={props.units === 1 ? "Line up with the window" : "Line up with each other"}>
        <For each={ALIGNS}>{([how, label, icon]) => <IconButton label={label} icon={icon} press={() => props.align(how)} />}</For>
      </div>
      <Show when={props.units > 2}>
        <div role="group" aria-label="Space out">
          <IconButton label="Space out evenly across" icon={SpaceAcrossIcon} press={() => props.spaceOut("across")} />
          <IconButton label="Space out evenly down" icon={SpaceDownIcon} press={() => props.spaceOut("down")} />
        </div>
      </Show>
      <div role="group" aria-label="Group and order">
        <Show when={props.canGroup}><IconButton label={`Group (${mod}G)`} icon={GroupIcon} press={props.group} /></Show>
        <Show when={props.canUngroup}><IconButton label={`Ungroup (${mod}Shift+G)`} icon={UngroupIcon} press={props.ungroup} /></Show>
        <IconButton label="Bring to front (])" icon={BringToFrontIcon} press={() => props.order("front")} />
        <IconButton label="Send to back ([)" icon={SendToBackIcon} press={() => props.order("back")} />
        <IconButton label={`${props.locked ? "Unlock" : "Lock"} (${mod}Shift+L)`} icon={props.locked ? UnlockIcon : LockIcon} press={props.lock} />
        <IconButton label={`${props.hidden ? "Show" : "Hide"} (${mod}Shift+H)`} icon={props.hidden ? ShownIcon : HiddenIcon} press={props.hide} />
        <IconButton label={`Duplicate (${mod}D)`} icon={DuplicateIcon} press={props.duplicate} />
        <IconButton label="Remove (Delete)" icon={TrashIcon} press={props.remove} />
      </div>
    </div>
  );
}
