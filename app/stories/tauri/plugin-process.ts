import { action } from "storybook/actions";

const log = action("process.relaunch");

export const relaunch = async () => log();
