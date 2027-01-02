import type { PropertyType } from "../../host";

export const TYPE_LABELS: Record<PropertyType, string> = {
  text: "Text",
  number: "Number",
  boolean: "Yes or no",
  date: "Date",
  datetime: "Date and time",
  link: "Link",
  enum: "Choice",
  list: "List",
};

/** The same rule the core checks: the name is also the type's file name. */
export const TYPE_NAME = /^[a-z0-9][a-z0-9-]{0,63}$/;
export const TYPE_NAME_FAULT = "Name the type with lowercase letters, digits and hyphens, starting with a letter or digit.";
export const typeId = (name: string) => name.trim().toLowerCase().replace(/\s+/g, "-");
