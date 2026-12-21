import type { NoteBadge } from "../../host";

const words = (value: string) => value.replaceAll("_", " ");

/** `merged \u2192 Name` for a note that has been replaced; null for an active note. */
export function statusBadge(badge: NoteBadge): string | null {
  if (badge.status === "active" && !badge.redirect) return null;
  const target = badge.redirect ? ` \u2192 ${badge.redirect.title}` : "";
  return `${badge.status === "active" ? words(badge.redirect_kind ?? "") : badge.status}${target}`;
}

/** The status and the extra labels of a note, for its link preview. */
export function previewBadge(badge: NoteBadge): string | null {
  const parts = [statusBadge(badge), badge.labels.length ? `also called ${badge.labels.join(", ")}` : null];
  return parts.filter(Boolean).join(" \u00b7 ") || null;
}
