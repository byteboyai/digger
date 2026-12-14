// A view switch must not rebuild the editor under an IME composition: it waits for the composition to end.

export class DeferredSwitch {
  private pending: boolean | null = null;

  constructor(
    private apply: (value: boolean) => void,
    private composing: () => boolean,
  ) {}

  /** The latest wish wins; applying one at once also drops whatever an interrupted composition left behind. */
  request(value: boolean): void {
    if (this.composing()) {
      this.pending = value;
      return;
    }
    this.pending = null;
    this.apply(value);
  }

  compositionEnded(): void {
    const value = this.pending;
    this.pending = null;
    if (value !== null) this.apply(value);
  }
}
