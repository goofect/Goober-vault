/** True for a key that belongs to an input method, such as the Enter that accepts a candidate.
 *  WebKit sends that Enter after the composition has ended, marked only by key code 229. */
export const composing = (event: KeyboardEvent) => event.isComposing || event.keyCode === 229;
