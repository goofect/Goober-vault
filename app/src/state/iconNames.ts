// "Show icon names": writes each picture button's name beside its picture (REQ-WRK-39). A switch
// of this device that starts off. The rules that draw the names are in features/icons/tooltip.css.

const KEY = "notes.iconNames";

export const iconNamesShown = (): boolean => localStorage.getItem(KEY) === "on";

export function applyIconNames(): void {
  document.documentElement.toggleAttribute("data-icon-names", iconNamesShown());
}

/** Turns the names on or off and returns whether they now show. */
export function toggleIconNames(): boolean {
  if (iconNamesShown()) localStorage.removeItem(KEY);
  else localStorage.setItem(KEY, "on");
  applyIconNames();
  return iconNamesShown();
}
