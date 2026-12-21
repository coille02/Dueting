declare module 'virtual:dueting-controller' {
  export function mount(
    native: { postMessage: (message: import('./settings').Command) => void },
    qualities: Record<string, string[]>,
    ModelList: {
      render: (options: import('./settings').Options, keySource: string) => void
      fetched: (ids: unknown[]) => void
    },
    archived: Record<string, string[]>,
  ): void
}
