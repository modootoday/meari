type Props = {};
export function Fixture(props: Props) {
  return (
    <div className="space-y-4 p-4">
      <div className="@container w-48 rounded-lg border border-zinc-300 bg-white p-2">
        <div className="flex flex-col gap-1.5 rounded bg-amber-100 p-2 text-amber-900 @[240px]:flex-row @[240px]:items-center @[240px]:justify-between @[240px]:bg-emerald-600 @[240px]:text-white">
          <span className="text-xs font-semibold">Narrow 192px</span>
          <span className="text-xs">stacked</span>
        </div>
      </div>
      <div className="@container w-96 rounded-lg border border-zinc-300 bg-white p-2">
        <div className="flex flex-col gap-1.5 rounded bg-amber-100 p-2 text-amber-900 @[240px]:flex-row @[240px]:items-center @[240px]:justify-between @[240px]:bg-emerald-600 @[240px]:text-white">
          <span className="text-xs font-semibold">Wide 384px</span>
          <span className="text-xs">horizontal</span>
        </div>
      </div>
    </div>
  );
}
