import { action } from "storybook/actions";

const log = action("dialog.open");

/** As if the user closed the file picker. */
export const open = async (options?: unknown): Promise<string[] | null> => {
  log(options);
  return null;
};
