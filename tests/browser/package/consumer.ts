import { initialize } from "./dist/index.js";

const library = await initialize();
const next: bigint = library.nextId(9007199254740993n);
const count: number = library.tick();
const message: string = library.echo("Suss");
// @ts-expect-error u64 must not cross the boundary as an imprecise number
library.nextId(9007199254740993);
// @ts-expect-error declaration must reflect the selected world
library.unavailable();
