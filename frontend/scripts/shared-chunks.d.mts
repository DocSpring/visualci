/** The part of a module's info the group reads. */
interface ModuleInfo {
  importedIds: string[]
  dynamicallyImportedIds: string[]
  code: string | null
}

/** A code-splitting group for Rolldown's `output.codeSplitting.groups`. */
export function sharedChunks(): {
  name: (id: string, ctx: { getModuleInfo(id: string): ModuleInfo | null }) => string | null
  tags: '$initial'[]
  includeDependenciesRecursively: boolean
}
