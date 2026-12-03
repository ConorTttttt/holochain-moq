import React from 'react';
import { Radio, Server, Tv, Wrench } from 'lucide-react';
import { BackendMode } from '../api/types';

export type AppMode = 'app' | 'workbench';
export type AppView = 'browse' | 'watch' | 'studio';
export type ActiveTab = 'pipeline' | 'discovery' | 'wire' | 'phases';

interface TopBarProps {
  mode: AppMode;
  onToggleMode: () => void;
  backendMode: BackendMode;
  onToggleBackendMode: () => void;
  appView: AppView;
  onSelectAppView: (view: AppView) => void;
  onOpenProfile: () => void;
  activeTab: ActiveTab;
  onSelectTab: (tab: ActiveTab) => void;
}

const WORKBENCH_NAV_ITEMS: { id: ActiveTab; label: string; mobileLabel: string }[] = [
  { id: 'pipeline', label: 'Live Pipeline', mobileLabel: 'Pipeline' },
  { id: 'discovery', label: 'Discovery & TLS', mobileLabel: 'Discovery' },
  { id: 'wire', label: 'Wire & Contracts', mobileLabel: 'Wire' },
  { id: 'phases', label: 'Phases & DNA', mobileLabel: 'Phases' },
];

const APP_NAV_ITEMS: { id: AppView | 'profile'; label: string }[] = [
  { id: 'browse', label: 'Browse' },
  { id: 'watch', label: 'Watch' },
  { id: 'studio', label: 'Studio' },
  { id: 'profile', label: 'Profile' },
];

export const TopBar: React.FC<TopBarProps> = ({
  mode,
  onToggleMode,
  backendMode,
  onToggleBackendMode,
  appView,
  onSelectAppView,
  onOpenProfile,
  activeTab,
  onSelectTab,
}) => {
  const isAppMode = mode === 'app';
  const isRealBackend = backendMode === 'real';

  const handleAppNav = (id: AppView | 'profile') => {
    if (id === 'profile') {
      onOpenProfile();
      return;
    }
    onSelectAppView(id);
  };

  return (
    <header
      className={`sticky top-0 z-30 backdrop-blur-sm border-b transition-colors ${
        isAppMode
          ? 'bg-[#0B0E14]/95 border-white/10'
          : 'bg-white/95 border-slate-200'
      }`}
    >
      <div className="max-w-[1400px] mx-auto px-4 sm:px-6 h-16 flex items-center justify-between gap-8">
        {/* Zone 1: Single-line Brand Wordmark */}
        <a
          href="#top"
          onClick={(e) => {
            e.preventDefault();
            if (isAppMode) {
              onSelectAppView('browse');
            } else {
              onSelectTab('pipeline');
            }
          }}
          className={`font-display text-lg font-bold tracking-tight whitespace-nowrap shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 rounded ${
            isAppMode ? 'text-white' : 'text-slate-900'
          }`}
        >
          holochain-moq
        </a>

        {/* Zone 2: Clean single-line text navigation links */}
        <nav
          aria-label="Primary navigation"
          className="hidden md:flex items-center gap-7"
        >
          {isAppMode
            ? APP_NAV_ITEMS.map((item) => {
                const active = item.id !== 'profile' && appView === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => handleAppNav(item.id)}
                    aria-current={active ? 'page' : undefined}
                    className={`relative py-2 text-sm font-medium transition-colors whitespace-nowrap shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 rounded cursor-pointer ${
                      active
                        ? 'text-white'
                        : 'text-slate-400 hover:text-white'
                    }`}
                  >
                    {item.label}
                    {active && (
                      <span
                        aria-hidden="true"
                        className="absolute inset-x-0 -bottom-[17px] h-0.5 bg-blue-500"
                      />
                    )}
                  </button>
                );
              })
            : WORKBENCH_NAV_ITEMS.map((item) => {
                const active = activeTab === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => onSelectTab(item.id)}
                    aria-current={active ? 'page' : undefined}
                    className={`relative py-2 text-sm font-medium transition-colors whitespace-nowrap shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-600 rounded cursor-pointer ${
                      active
                        ? 'text-slate-900'
                        : 'text-slate-500 hover:text-slate-900'
                    }`}
                  >
                    {item.label}
                    {active && (
                      <span
                        aria-hidden="true"
                        className="absolute inset-x-0 -bottom-[17px] h-0.5 bg-blue-600"
                      />
                    )}
                  </button>
                );
              })}
        </nav>

        {/* Zone 3: Explicit Backend Mode Switcher + Workbench Mode Switcher */}
        <div className="flex items-center gap-2 shrink-0">
          <button
            type="button"
            onClick={onToggleBackendMode}
            data-testid="backend-mode-btn"
            title={
              isRealBackend
                ? 'Connected to real Holochain MoQ app-web backend (click to switch to Simulation)'
                : 'Running local Simulation Mode (click to switch to Real Backend)'
            }
            className={`inline-flex items-center gap-1.5 px-3 py-2 text-xs font-medium rounded-lg transition-colors whitespace-nowrap shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 cursor-pointer border ${
              isRealBackend
                ? isAppMode
                  ? 'text-emerald-200 bg-emerald-500/15 hover:bg-emerald-500/25 border-emerald-500/35'
                  : 'text-emerald-800 bg-emerald-50 hover:bg-emerald-100 border-emerald-300'
                : isAppMode
                  ? 'text-amber-200 bg-amber-500/15 hover:bg-amber-500/25 border-amber-500/35'
                  : 'text-amber-800 bg-amber-50 hover:bg-amber-100 border-amber-300'
            }`}
          >
            {isRealBackend ? (
              <>
                <Server className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                <span>Real Backend</span>
              </>
            ) : (
              <>
                <Radio className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                <span>Simulation</span>
              </>
            )}
          </button>
          <button
            type="button"
            onClick={onToggleMode}
            data-testid="mode-switcher-btn"
            className={`inline-flex items-center gap-2 px-4 py-2 text-sm font-medium rounded-lg transition-colors whitespace-nowrap shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 cursor-pointer ${
              isAppMode
                ? 'text-slate-100 bg-white/[0.08] hover:bg-white/[0.15] border border-white/15'
                : 'text-white bg-slate-900 hover:bg-slate-800'
            }`}
          >
            {isAppMode ? (
              <>
                <Wrench className="w-4 h-4 text-blue-400" aria-hidden="true" />
                <span>Workbench Mode</span>
              </>
            ) : (
              <>
                <Tv className="w-4 h-4 text-blue-300" aria-hidden="true" />
                <span>App Mode</span>
              </>
            )}
          </button>
        </div>
      </div>

      {/* Compact mobile navigation row */}
      <nav
        aria-label="Mobile navigation"
        className={`grid grid-cols-4 md:hidden gap-1 px-3 pb-2 border-t ${
          isAppMode ? 'border-white/10' : 'border-slate-100'
        }`}
      >
        {isAppMode
          ? APP_NAV_ITEMS.map((item) => {
              const active = item.id !== 'profile' && appView === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => handleAppNav(item.id)}
                  aria-current={active ? 'page' : undefined}
                  className={`py-1.5 text-center text-xs font-medium whitespace-nowrap rounded-md transition-colors cursor-pointer ${
                    active
                      ? 'bg-white/12 text-white'
                      : 'text-slate-400 hover:text-white'
                  }`}
                >
                  {item.label}
                </button>
              );
            })
          : WORKBENCH_NAV_ITEMS.map((item) => {
              const active = activeTab === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => onSelectTab(item.id)}
                  aria-current={active ? 'page' : undefined}
                  aria-label={item.label}
                  className={`py-1.5 text-center text-xs font-medium whitespace-nowrap rounded-md transition-colors cursor-pointer ${
                    active
                      ? 'bg-slate-100 text-slate-900'
                      : 'text-slate-600 hover:text-slate-900'
                  }`}
                >
                  {item.mobileLabel}
                </button>
              );
            })}
      </nav>
    </header>
  );
};
