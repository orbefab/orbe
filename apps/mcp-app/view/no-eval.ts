// zod builds faster checks with `new Function` where it may. Some apps forbid that and report each
// try as an error, so it goes without. Import this before anything that brings zod.
Object.assign(globalThis, { __zod_globalConfig: { jitless: true } });
