type Props = {};
export function Fixture(props: Props) {
  return (
    <div className="relative h-80 w-full bg-slate-100 p-4">
      <div className="relative z-10 flex items-center justify-between rounded-lg border border-zinc-200 bg-white px-3 py-2">
        <span className="text-sm font-semibold text-zinc-900">Workspace</span>
        <span className="rounded bg-zinc-100 px-2 py-0.5 text-xs text-zinc-700">Menu</span>
      </div>
      <div className="relative z-0 mt-3 rounded-lg border border-zinc-200 bg-white p-3">
        <p className="text-sm text-zinc-700">Document layer underneath overlays.</p>
      </div>
      <div
        role="dialog"
        aria-label="Quick actions"
        data-overlay="popover"
        className="absolute top-12 right-5 z-20 w-44 rounded-lg border border-zinc-200 bg-white p-2.5 shadow-md"
      >
        <p className="text-xs font-semibold text-zinc-900">Popover Layer</p>
        <p className="mt-1 text-xs text-zinc-500">z-20 above base</p>
      </div>
      <div
        data-portal="root"
        aria-hidden="true"
        className="fixed inset-0 z-30 bg-slate-900/45"
      ></div>
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Confirm action"
        data-overlay="modal"
        data-portal-target="root"
        className="fixed top-16 left-20 z-40 w-80 rounded-xl border border-zinc-200 bg-white p-4 shadow-lg"
      >
        <h3 className="text-sm font-semibold text-zinc-900">Modal Portal</h3>
        <p className="mt-1 text-xs text-zinc-600">
          Stacked at z-40 above backdrop z-30 and popover z-20.
        </p>
        <div className="mt-3 flex justify-end gap-2">
          <button className="rounded border border-zinc-300 bg-white px-2.5 py-1 text-xs font-medium text-zinc-700">
            Cancel
          </button>
          <button className="rounded bg-blue-600 px-2.5 py-1 text-xs font-medium text-white">
            Confirm
          </button>
        </div>
      </div>
    </div>
  );
}
