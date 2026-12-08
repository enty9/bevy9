import { createContext } from "react";
import { EMPTY_EXTENSIONS } from "./editorExtensions.ts";

/** Context supplying project-contributed inspector widget constraints to `SchemaField`. */
export const InspectorWidgets = createContext(EMPTY_EXTENSIONS.inspectors);
