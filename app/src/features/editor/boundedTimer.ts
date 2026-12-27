/** Runs `run` once calls to `poke` have paused for `wait` ms, and no later than `maxWait` ms
 *  after the first of them: work that keeps being put off still happens while a person
 *  types without pausing. */
export function boundedTimer(run: () => void, wait: number, maxWait: number) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let since: number | null = null;
  const cancel = () => {
    clearTimeout(timer);
    since = null;
  };
  return {
    cancel,
    poke(): void {
      const now = Date.now();
      since ??= now;
      clearTimeout(timer);
      timer = setTimeout(() => {
        cancel();
        run();
      }, Math.max(0, Math.min(wait, since + maxWait - now)));
    },
  };
}
