// Release versions (`X.Y.Z`, as crates/rainshadow-version prints them). Every push to main
// releases every client and the server images under one number, so the newest release the
// update check finds is also what a server should be running.

/** `[major, minor, patch]` of `X.Y.Z` (a leading `v`, and any `-pre`/`+build`/` (hash)` tail,
 *  ignored); null when it isn't a version. */
export function parseVersion(v: string | null | undefined): [number, number, number] | null {
  const m = /^v?(\d+)\.(\d+)\.(\d+)/.exec((v ?? "").trim());
  return m ? [Number(m[1]), Number(m[2]), Number(m[3])] : null;
}

/** Is `candidate` a newer release than `current`? False when either isn't a version. */
export function isNewer(candidate: string | null | undefined, current: string | null | undefined): boolean {
  const a = parseVersion(candidate);
  const b = parseVersion(current);
  if (!a || !b) return false;
  if (a[0] !== b[0]) return a[0] > b[0];
  if (a[1] !== b[1]) return a[1] > b[1];
  return a[2] > b[2];
}
