const DEFAULT_MAX_THUMBNAIL_ENTRIES = 500;

/** Bounded LRU cache for base64 asset thumbnails, persisted across Content Browser tab switches. */
export class ThumbnailLruCache {
  private readonly entries = new Map<string, string>();
  private activeProjectRoot: string | null = null;
  private readonly maxEntries: number;

  constructor(maxEntries = DEFAULT_MAX_THUMBNAIL_ENTRIES) {
    this.maxEntries = maxEntries;
  }

  /** Builds a canonical cache key scoped to project root, asset UUID, and content hash. */
  static makeKey(projectRoot: string, uuid: string, sourceHash: string): string {
    return `${projectRoot}:${uuid}:${sourceHash}`;
  }

  /** Clears cached thumbnails whenever the active project changes. */
  syncProjectRoot(projectRoot: string | null): boolean {
    if (this.activeProjectRoot === projectRoot) {
      return false;
    }
    this.activeProjectRoot = projectRoot;
    this.entries.clear();
    return true;
  }

  /** Returns a cached thumbnail data URL and refreshes its LRU recency. */
  get(key: string): string | undefined {
    const value = this.entries.get(key);
    if (value !== undefined) {
      this.entries.delete(key);
      this.entries.set(key, value);
    }
    return value;
  }

  /** Checks whether the cache already stores a thumbnail for `key`. */
  has(key: string): boolean {
    return this.entries.has(key);
  }

  /** Inserts or refreshes a thumbnail entry and evicts the oldest entries past capacity. */
  set(key: string, dataUrl: string): void {
    if (this.entries.has(key)) {
      this.entries.delete(key);
    }
    this.entries.set(key, dataUrl);
    while (this.entries.size > this.maxEntries) {
      const oldestKey = this.entries.keys().next().value;
      if (oldestKey === undefined) {
        break;
      }
      this.entries.delete(oldestKey);
    }
  }

  /** Copies all cached entries into a plain object snapshot for component hydration. */
  toRecord(): Record<string, string> {
    const out: Record<string, string> = {};
    for (const [k, v] of this.entries.entries()) {
      out[k] = v;
    }
    return out;
  }

  /** Removes all cached thumbnail entries. */
  clear(): void {
    this.entries.clear();
  }

  /** Number of cached thumbnail entries. */
  get size(): number {
    return this.entries.size;
  }
}

/** Shared session-level thumbnail cache surviving bottom dock tab switches. */
export const sharedThumbnailCache = new ThumbnailLruCache(DEFAULT_MAX_THUMBNAIL_ENTRIES);
