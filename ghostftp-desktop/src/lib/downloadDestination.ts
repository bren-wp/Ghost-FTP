// Ghost FTP by Brendigo — Brendigo LTD
// Pohranjujemo samo uspješno dohvaćenu odredišnu putanju, nikad grešku.
export async function resolveDownloadDestination(
  configured: string,
  cache: { current: string | null },
  resolve: () => Promise<string>,
  reportError: (error: unknown) => void,
): Promise<string | null> {
  if (configured) return configured;
  if (cache.current) return cache.current;
  try {
    const folder = await resolve();
    if (folder) cache.current = folder;
    return folder || null;
  } catch (error) {
    reportError(error);
    return null;
  }
}
