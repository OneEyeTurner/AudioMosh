/** Whether the member folded Ready to play to pucks or unfolded it, kept for the session so the room page
 * remounting does not undo it. Null until they choose: the window's width decides then. Never saved. */
export const listFold = $state<{ choice: boolean | null }>({ choice: null });
