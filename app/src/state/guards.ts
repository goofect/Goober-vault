// Two guards that keep your own CSS from taking away the focus outline and from moving things when
// the system asks for less motion (REQ-WRK-37). Both start on. They are switches of this device,
// kept outside the vault, so a shared vault cannot turn them off. The rules are in styles/guards.css.

export type Guard = "focus" | "motion";

const key = (guard: Guard) => `notes.guard.${guard}`;
const attribute = (guard: Guard) => `data-guard-${guard}`;

export const guardOn = (guard: Guard): boolean => localStorage.getItem(key(guard)) !== "off";

function mark(guard: Guard, on: boolean): void {
  if (on) document.documentElement.removeAttribute(attribute(guard));
  else document.documentElement.setAttribute(attribute(guard), "off");
}

export function applyGuards(): void {
  void import("../styles/guards.css");
  for (const guard of ["focus", "motion"] as const) mark(guard, guardOn(guard));
}

/** Turns a guard over and returns whether it is now on. */
export function toggleGuard(guard: Guard): boolean {
  const on = !guardOn(guard);
  if (on) localStorage.removeItem(key(guard));
  else localStorage.setItem(key(guard), "off");
  mark(guard, on);
  return on;
}
