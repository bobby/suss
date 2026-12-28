__attribute__((import_module("$root"), import_name("step")))
extern unsigned step(unsigned);
unsigned run(unsigned x) { return step(x); }
