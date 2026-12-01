// Ghost FTP by Brendigo
export type DeleteResult = { deleted: number; failure?: { error: unknown } };

// Ne ponavljamo destruktivne operacije nakon djelomičnog neuspjeha.
export async function deleteBatch<T>(
  items: readonly T[],
  remove: (item: T) => Promise<void>,
  isCurrent: () => boolean,
): Promise<DeleteResult> {
  let deleted = 0;
  for (const item of items) {
    if (!isCurrent()) return { deleted, failure: { error: new Error("The active location changed.") } };
    try {
      await remove(item);
      deleted++;
    } catch (error) {
      return { deleted, failure: { error } };
    }
  }
  return { deleted };
}
