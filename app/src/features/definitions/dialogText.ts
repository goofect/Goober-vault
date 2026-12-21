import { errorText } from "../../host";

/** A Host error as interface text: without its internal prefix, saying "relation". */
export function dialogError(error: unknown): string {
  return errorText(error)
    .replace(/^(property patch rejected|invalid query): /, "")
    .replace(/\bPredicate\b/g, "Relation");
}

export function errorCode(error: unknown): string | undefined {
  return error && typeof error === "object" && "code" in error ? String(error.code) : undefined;
}

export const CHANGED_MESSAGE = "This file changed since you opened it. Review it and try again.";
