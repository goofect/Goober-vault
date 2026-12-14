import { host } from "../../host";
import { openCreated } from "../../state/vault";
import { openConstructorPicker } from "./pickerState";

export interface ConstructorCreationOptions {
  schemaHints?: string[];
  schemaId?: string;
  title?: string;
  plainNotePath?: string;
  onCreated?: () => void;
}

export function openConstructorCreation(options: ConstructorCreationOptions = {}) {
  openConstructorPicker({
    schemaHints: options.schemaHints,
    schemaId: options.schemaId,
    title: options.title,
    onCreate: async (schemaId, title) => {
      const path = await host.constructorCreate(schemaId, title);
      options.onCreated?.();
      openCreated(path);
    },
    onCreatePlainNote: options.plainNotePath
      ? async () => {
          const path = await host.noteCreate(options.plainNotePath!);
          openCreated(path);
        }
      : undefined,
  });
}
