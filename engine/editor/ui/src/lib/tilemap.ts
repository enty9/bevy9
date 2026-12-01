export interface Layer {
  name: string; visible: boolean; z_offset: number; width: number; height: number;
  tiles: (number | null)[];
  metadata: { tile_index: number; solid: boolean; tag: string }[];
}
export interface Tilemap {
  schema_version: number; tileset_texture: string | null; tile_size: [number, number];
  grid_columns: number; grid_rows: number; layers: Layer[];
}
export type Tool = "Brush" | "Erase" | "Fill" | "Rectangle";
export type Cell = [number, number];

export function newLayer(name: string, width: number, height: number, z_offset: number): Layer {
  return { name, width, height, z_offset, visible: true, tiles: Array(width * height).fill(null), metadata: [] };
}

/** Paint a four-connected region, inclusive rectangle, or continuous stroke between pointer samples. */
export function paint(layer: Layer, tool: Tool, from: Cell, to: Cell, tile: number): Layer {
  const { width, height } = layer;
  if ([from, to].some(([x, y]) => x < 0 || x >= width || y < 0 || y >= height)) return layer;
  const tiles = layer.tiles.slice();
  const value = tool === "Erase" ? null : tile;
  let [x, y] = from;
  const [u, v] = to;
  if (tool === "Fill") {
    const first = y * width + x;
    const old = tiles[first];
    if (old === value) return layer;
    const stack = [first];
    tiles[first] = value;
    const visit = (i: number) => { if (tiles[i] === old) { tiles[i] = value; stack.push(i); } };
    while (stack.length) {
      const i = stack.pop()!;
      if (i % width > 0) visit(i - 1);
      if (i % width + 1 < width) visit(i + 1);
      if (i >= width) visit(i - width);
      if (i + width < tiles.length) visit(i + width);
    }
  } else if (tool === "Rectangle") {
    for (let row = Math.min(y, v); row <= Math.max(y, v); row++) {
      tiles.fill(value, row * width + Math.min(x, u), row * width + Math.max(x, u) + 1);
    }
  } else {
    const dx = Math.abs(u - x), dy = -Math.abs(v - y);
    let err = dx + dy;
    for (;;) {
      tiles[y * width + x] = value;
      if (x === u && y === v) break;
      const twice = 2 * err;
      if (twice >= dy) { err += dy; x += Math.sign(u - x); }
      if (twice <= dx) { err += dx; y += Math.sign(v - y); }
    }
  }
  return { ...layer, tiles };
}
