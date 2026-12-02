export interface ExtensionTab {
  title: string;
  schema: { type: "array"; items: { type: "object"; properties: Record<string, {
    type: "integer" | "number" | "string" | "boolean"; title?: string;
  }> } };
}

export interface EditorExtensions {
  tabs: Record<string, ExtensionTab>;
  inspectors: Record<string, Record<string, { title: string; minimum: number; maximum: number; multipleOf: number }>>;
}

export const EMPTY_EXTENSIONS: EditorExtensions = { tabs: {}, inspectors: {} };

export function isProjectQuery(name: string): name is `game.${string}` {
  return /^game(?:\.[A-Za-z0-9_]+)+$/.test(name);
}

/** Validate project query results before passing untyped JSON to React. */
export function tableRows(tab: ExtensionTab, data: unknown): string[][] {
  if (!Array.isArray(data)) throw new Error("Project query did not return a list of rows");
  return data.map((row: unknown, i) => {
    if (!row || typeof row !== "object" || Array.isArray(row)) throw new Error(`Invalid object in row ${i + 1}`);
    return Object.entries(tab.schema.items.properties).map(([field, column]) => {
      const value = (row as Record<string, unknown>)[field];
      if (!Object.hasOwn(row, field) || value == null) return "—";
      if (column.type === "integer" ? !Number.isSafeInteger(value) : typeof value !== column.type) {
        throw new Error(`Invalid ${column.type} in row ${i + 1}, field '${field}'`);
      }
      return String(value);
    });
  });
}
