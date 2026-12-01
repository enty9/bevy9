export const SPRITE_ANIMATION = "engine_scene::sprite_animation::SpriteAnimation";

export interface SpriteClip {
  name: string;
  frames: number[];
  fps: number;
  next: number | null;
}

export interface SpriteAnimation {
  initial: number;
  clips: SpriteClip[];
}

export const defaultAnimation = (): SpriteAnimation => ({
  initial: 0,
  clips: [{ name: "Idle", frames: [0], fps: 8, next: 0 }],
});

/** Removing a state reindexes surviving links; a link to the removed state becomes a hold. */
export function removeClip<T extends { next: number | null }>(
  machine: { initial: number; clips: T[] }, removed: number,
) {
  const shift = (i: number) => i > removed ? i - 1 : i;
  return {
    initial: machine.initial === removed ? 0 : shift(machine.initial),
    clips: machine.clips.filter((_, i) => i !== removed).map(clip => ({
      ...clip, next: clip.next === null || clip.next === removed ? null : shift(clip.next),
    })),
  };
}

export function parseFrames(sequence: string, atlasSize: number | null): number[] | null {
  const values = sequence.trim().split(/[\s,]+/);
  if (!values.every(s => /^\d+$/.test(s))) return null;
  const frames = values.map(Number);
  return frames.every(n => Number.isSafeInteger(n) && (atlasSize === null || n < atlasSize)) ? frames : null;
}
