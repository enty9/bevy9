import { useState } from "react";
import { parseFrames, removeClip, type SpriteAnimation, type SpriteClip } from "../lib/spriteAnimation";

// A clip draft can contain an incomplete frame list while typing. Only apply valid machines to ECS/history.
export function SpriteAnimationEditor({ value, atlasSize, onApply }: {
  value: SpriteAnimation;
  atlasSize: number | null;
  onApply: (machine: SpriteAnimation) => void;
}) {
  const [draft, setDraft] = useState(() => ({ initial: value.initial, clips: value.clips.map(c => ({ ...c, sequence: c.frames.join(", ") })) }));
  const [error, setError] = useState("");
  const { clips } = draft;
  const options = clips.map((c,i) => <option key={i} value={i}>{i+1}: {c.name}</option>);
  function edit(i: number, patch: Partial<(typeof clips)[number]>) {
    setDraft(d => ({...d, clips: d.clips.map((c,k) => k === i ? {...c,...patch} : c)}));
  }
  function apply() {
    if (!clips[draft.initial]) { setError("Choose a starting clip."); return; }
    const states: SpriteClip[] = [];
    for (const [i, c] of clips.entries()) {
      const frames = parseFrames(c.sequence, atlasSize);
      if (!frames) {
        setError(`Clip ${i + 1}: enter atlas indices ${atlasSize === null ? "starting at 0" : `from 0 to ${atlasSize - 1}`}.`); return;
      }
      if (!c.name.trim() || !Number.isFinite(c.fps) || c.fps <= 0 || c.fps > 240 || (c.next !== null && !clips[c.next])) {
        setError(`Clip ${i + 1}: choose a name, a playback rate (0 < FPS ≤ 240) and a valid finish action.`); return;
      }
      states.push({name: c.name.trim(), frames, fps: c.fps, next: c.next});
    }
    setError(""); onApply({initial: draft.initial, clips: states});
  }
  return <div className="clip-editor"><p className="muted">{atlasSize === null
    ? "For playback, assign a SpriteDesc texture and enable Atlas Grid in its import settings."
    : `Sprite atlas: ${atlasSize} frames (indices 0–${atlasSize - 1}).`}</p>
    <label>Starting clip<select value={draft.initial} onChange={e => setDraft({...draft, initial: Number(e.target.value)})}>{options}</select></label>
    {clips.map((c,i) => <fieldset key={i}><legend>Clip {i+1}</legend>
      <label>Name<input value={c.name} onChange={e => edit(i,{name:e.target.value})} /></label>
      <label>Atlas frames<input value={c.sequence} onChange={e => edit(i,{sequence:e.target.value})} placeholder="0, 1, 2, 1" /></label>
      <label>FPS<input type="number" value={c.fps || ""} min="0.01" max="240" step="any" onChange={e => edit(i,{fps: Number(e.target.value)})} /></label>
      <label>On finish<select value={c.next ?? -1} onChange={e => edit(i,{next: e.target.value === "-1" ? null : Number(e.target.value)})}><option value={-1}>Hold last frame</option>{options}</select></label>
      <button type="button" onClick={() => setDraft(d => removeClip(d, i))}>Remove clip</button>
    </fieldset>)}
    {error && <p role="alert">{error}</p>}
    <button type="button" onClick={() => setDraft({...draft, clips: [...clips,{name:`Clip ${clips.length+1}`, frames: [], sequence:"0", fps:8, next:clips.length}]})}>Add clip</button>
    <button type="button" className="primary" disabled={!clips.length} onClick={apply}>Apply clips</button>
  </div>;
}
