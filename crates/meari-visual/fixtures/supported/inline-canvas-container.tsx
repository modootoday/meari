type Props = {};
export function Fixture(props: Props) {
  return (
    <div className="p-4">
      <div
        data-meari-surface="stage"
        className="relative h-64 w-full overflow-hidden rounded-xl border border-zinc-300 bg-slate-900"
      >
        <div className="absolute -top-6 -left-6 h-32 w-48 rounded-2xl bg-sky-500 opacity-80"></div>
        <div className="absolute -right-6 -bottom-6 h-32 w-48 rounded-2xl bg-emerald-500 opacity-80"></div>
        <div className="absolute top-3 left-3 flex items-center gap-2 rounded-lg border border-zinc-200 bg-white px-3 py-1.5">
          <span className="size-2.5 rounded-full bg-blue-600"></span>
          <span className="text-xs font-semibold text-zinc-800">Surface</span>
        </div>
        <div className="absolute right-3 bottom-3 flex items-center gap-2 rounded-lg border border-zinc-700 bg-zinc-800 px-3 py-1.5">
          <span className="text-xs font-medium text-zinc-100">100%</span>
        </div>
      </div>
    </div>
  );
}
