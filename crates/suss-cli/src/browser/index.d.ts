import type { ImportObject, Root } from "./bindings.js";
export type { ImportObject, Root };
export declare function initialize(
  ...args: {} extends ImportObject ? [imports?: ImportObject] : [imports: ImportObject]
): Promise<Root>;
