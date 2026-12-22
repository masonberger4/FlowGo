/**
 * Sends the edits of a setup that is stored whole one after another. Each
 * edit carries the whole setup, so two on their way at once could be stored
 * in either order, and the later one stored would undo the other.
 */
export class EditQueue {
  private last: Promise<unknown> = Promise.resolve();
  private count = 0;

  /** Edits are on their way, so what the engine has stored is not the latest. */
  get waiting(): boolean {
    return this.count > 0;
  }

  /** Runs `send` once the edits before it are done. `send` must not reject. */
  async add<T>(send: () => Promise<T>): Promise<T> {
    this.count++;
    const sent = this.last.then(send);
    this.last = sent;
    try {
      return await sent;
    } finally {
      this.count--;
    }
  }
}
