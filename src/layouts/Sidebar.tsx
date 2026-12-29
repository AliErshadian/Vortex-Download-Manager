import logo from "@/assets/logo.svg";
import { useAppStore } from "@/store/appStore";
import { NAV_GROUPS } from "./navigation";

export function Sidebar() {
  const page = useAppStore((s) => s.page);
  const navigate = useAppStore((s) => s.navigate);
  const counts = useAppStore((s) => s.dashboard?.counts);
  const appInfo = useAppStore((s) => s.appInfo);

  return (
    <aside className="flex w-[68px] shrink-0 flex-col border-r border-line bg-sidebar lg:w-60">
      <div className="flex h-16 items-center gap-3 px-4 lg:px-5">
        <img src={logo} alt="" className="size-9" />
        <div className="hidden lg:block">
          <p className="text-[15px] font-semibold tracking-[0.18em]">VORTEX</p>
          <p className="text-[11px] text-faint">Download Manager</p>
        </div>
      </div>
      <nav aria-label="Main navigation" className="flex-1 overflow-y-auto px-3 py-3">
        {NAV_GROUPS.map((group) => (
          <div key={group.title} className="mb-5">
            <p className="mb-1.5 hidden px-3 text-[10.5px] font-semibold tracking-[0.12em] text-faint uppercase lg:block">
              {group.title}
            </p>
            <ul className="space-y-0.5">
              {group.items.map((item) => {
                const active = item.id === page;
                const count = counts && item.count ? item.count(counts) : null;
                return (
                  <li key={item.id}>
                    <button
                      onClick={() => navigate(item.id)}
                      aria-current={active ? "page" : undefined}
                      title={item.label}
                      className={`relative flex h-9 w-full items-center justify-center gap-3 rounded-lg px-3 text-[13px] transition-colors duration-150 lg:justify-start ${
                        active ? "bg-accent/12 font-medium text-ink" : "text-muted hover:bg-white/[0.04] hover:text-ink"
                      }`}
                    >
                      {active && <span className="absolute top-2 bottom-2 -left-3 w-[3px] rounded-r-full bg-accent" />}
                      <item.icon className={`size-[17px] shrink-0 ${active ? "text-accent" : ""}`} strokeWidth={1.8} />
                      <span className="hidden flex-1 text-left lg:block">{item.label}</span>
                      {count != null && (
                        <span className={`tabular hidden text-[11px] lg:block ${active ? "text-ink/80" : "text-faint"}`}>{count}</span>
                      )}
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>
        ))}
      </nav>
      {appInfo && (
        <div className="hidden border-t border-line px-5 py-3 text-[11px] text-faint lg:block">
          Version {appInfo.version} · {appInfo.platform}
        </div>
      )}
    </aside>
  );
}
