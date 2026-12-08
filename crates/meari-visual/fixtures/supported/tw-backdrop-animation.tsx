type Props = {};
export function Fixture(props: Props) {
  return (
    <div className="p-4">
      <div className="relative h-60 w-full overflow-hidden rounded-xl border border-zinc-300 bg-slate-100">
        <div className="absolute top-4 left-4 h-24 w-36 rounded-lg bg-sky-500"></div>
        <div className="absolute top-12 left-28 h-28 w-40 rounded-full bg-amber-400"></div>
        <div className="absolute right-6 bottom-6 h-24 w-36 rounded-lg bg-rose-500"></div>
        <div className="relative z-10 m-8 rounded-xl border border-white/70 bg-white/60 p-4 backdrop-blur-md">
          <div className="flex items-center justify-between">
            <span className="text-sm font-semibold text-zinc-900">Backdrop &amp; Timeline</span>
            <span className="animate-pulse rounded bg-blue-600 px-2 py-0.5 text-xs font-medium text-white [animation-duration:1000ms] [animation-timing-function:steps(4,end)]">
              Midpoint
            </span>
          </div>
          <p className="mt-2 text-xs text-zinc-700">
            Frosted blur panel over shapes with stepped animation at t=600ms.
          </p>
        </div>
      </div>
    </div>
  );
}
