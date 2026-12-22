/** Names Dockview's own tabs for a person's CSS (REQ-WRK-22). Dockview draws new ones when
 *  tabs are added or moved, so this runs after each layout change. */
export function nameTabs(area: HTMLElement): void {
  for (const tab of area.querySelectorAll<HTMLElement>(".dv-tab:not([data-part])")) tab.dataset.part = "tab";
}
