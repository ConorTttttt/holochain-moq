import { useModalFocus } from './useModalFocus';
import React, { useEffect, useRef, useState } from 'react';
import {
  Activity,
  Compass,
  FlaskConical,
  Grid2x2,
  Heart,
  Home,
  Menu,
  Radio,
  Search,
  Server,
  Settings,
  User,
  Video,
  Wrench,
  X,
} from 'lucide-react';
import { BackendMode } from '../../api/types';
import { ActiveTab, AppMode, AppView } from '../TopBar';
import { ChannelAvatar } from '../ChannelAvatar';

interface AppShellProps {
  mode: AppMode;
  onToggleMode: () => void;
  backendMode: BackendMode;
  onToggleBackendMode: () => void;
  appView: AppView;
  onSelectAppView: (view: AppView) => void;
  searchQuery: string;
  onSearchQueryChange: (query: string) => void;
  onSubmitSearch: (query: string) => void;
  localProfileName: string;
  localAvatarUrl: string | null;
  onOpenOwnProfile: () => void;
  isLiveBroadcasting?: boolean;
  activeTab: ActiveTab;
  onSelectTab: (tab: ActiveTab) => void;
  children: React.ReactNode;
}

interface NavItem {
  id: AppView;
  label: string;
  icon: React.ComponentType<{ className?: string; 'aria-hidden'?: boolean }>;
}

const PRIMARY_NAV: NavItem[] = [
  { id: 'browse', label: 'Home', icon: Home },
  { id: 'following', label: 'Following', icon: Heart },
  { id: 'directory', label: 'Browse', icon: Compass },
  { id: 'categories', label: 'Categories', icon: Grid2x2 },
  { id: 'search', label: 'Search', icon: Search },
];

const CREATOR_NAV: NavItem[] = [
  { id: 'studio', label: 'Broadcaster Studio', icon: Video },
  { id: 'profile', label: 'Channel Profile', icon: User },
  { id: 'settings', label: 'Settings', icon: Settings },
];

const ADVANCED_NAV: NavItem[] = [
  { id: 'diagnostics', label: 'Network Diagnostics', icon: Activity },
  { id: 'labs', label: 'Protocol Labs', icon: FlaskConical },
];

export const AppShell: React.FC<AppShellProps> = ({
  onToggleMode,
  backendMode,
  onToggleBackendMode,
  appView,
  onSelectAppView,
  searchQuery,
  onSearchQueryChange,
  onSubmitSearch,
  localProfileName,
  localAvatarUrl,
  onOpenOwnProfile,
  isLiveBroadcasting = false,
  children,
}) => {
  const [drawerOpen, setDrawerOpen] = useState(false);
  const drawerRef = useRef<HTMLDivElement>(null);
  useModalFocus(drawerRef, drawerOpen);
  const isRealBackend = backendMode === 'real';

  useEffect(() => {
    if (!drawerOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setDrawerOpen(false);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [drawerOpen]);

  const handleNavClick = (view: AppView) => {
    if (view === 'profile') {
      onOpenOwnProfile();
    } else {
      onSelectAppView(view);
    }
    setDrawerOpen(false);
  };

  const renderNavSection = (
    title: string,
    items: NavItem[],
    isAdvanced = false
  ) => (
    <div className="space-y-1">
      <p
        className={`px-3 pb-1 text-[11px] font-semibold uppercase tracking-wider ${
          isAdvanced ? 'text-slate-400' : 'text-slate-400'
        }`}
      >
        {title}
      </p>
      {items.map((item) => {
        const Icon = item.icon;
        const active = appView === item.id;
        return (
          <button
            key={item.id}
            type="button"
            onClick={() => handleNavClick(item.id)}
            aria-current={active ? 'page' : undefined}
            className={`w-full min-h-[44px] px-3 py-2 rounded-xl flex items-center gap-3 text-sm font-medium transition-colors cursor-pointer ${
              active
                ? 'bg-white/[0.10] text-white'
                : 'text-slate-300 hover:bg-white/[0.06] hover:text-white'
            }`}
          >
            <Icon
              className={`w-4 h-4 shrink-0 ${
                active
                  ? item.id === 'studio'
                    ? 'text-[#E11D48]'
                    : 'text-[#60A5FA]'
                  : 'text-slate-400'
              }`}
              aria-hidden={true}
            />
            <span className="truncate">{item.label}</span>
            {item.id === 'studio' && isLiveBroadcasting && (
              <span
                aria-label="Currently live"
                className="ml-auto w-2 h-2 rounded-full bg-[#E11D48] shrink-0"
              />
            )}
          </button>
        );
      })}
    </div>
  );

  const sidebarContent = (
    <div className="flex flex-col h-full justify-between gap-6 py-4 px-3">
      <div className="space-y-6">
        {renderNavSection('Discover', PRIMARY_NAV)}
        {renderNavSection('Creator & Account', CREATOR_NAV)}
      </div>

      {/* Clearly separated Advanced / Developer section */}
      <div className="pt-4 border-t border-white/[0.08] space-y-3">
        {renderNavSection('Advanced', ADVANCED_NAV, true)}
        <button
          type="button"
          onClick={() => {
            setDrawerOpen(false);
            onToggleMode();
          }}
          data-testid="mode-switcher-btn"
          className="w-full min-h-[44px] px-3 py-2 rounded-xl flex items-center gap-3 text-xs font-medium text-slate-300 hover:text-white bg-white/[0.04] hover:bg-white/[0.09] border border-white/[0.08] transition-colors cursor-pointer"
        >
          <Wrench className="w-4 h-4 text-blue-400 shrink-0" aria-hidden="true" />
          <span className="truncate">Developer Workbench</span>
        </button>
      </div>
    </div>
  );

  return (
    <div className="min-h-screen flex flex-col bg-[#0A0B0F] text-[#F8FAFC]">
      {/* Accessible Skip Link */}
      <a
        href="#main-content"
        className="sr-only focus:not-sr-only focus:fixed focus:top-3 focus:left-3 focus:z-50 focus:px-4 focus:py-2.5 focus:rounded-xl focus:bg-blue-600 focus:text-white focus:text-xs focus:font-semibold"
      >
        Skip to main content
      </a>

      {/* Sticky Top Header */}
      <header className="sticky top-0 z-30 h-16 bg-[#0E1016]/95 backdrop-blur-md border-b border-white/[0.08]">
        <div className="h-full max-w-[1920px] mx-auto px-3 sm:px-5 flex items-center justify-between gap-3">
          {/* Left: Mobile Menu Toggle + Brand */}
          <div className="flex items-center gap-2 sm:gap-3 shrink-0">
            <button
              type="button"
              onClick={() => setDrawerOpen(true)}
              aria-label="Open navigation menu"
              aria-expanded={drawerOpen}
              className="lg:hidden min-w-[44px] min-h-[44px] inline-flex items-center justify-center rounded-xl text-slate-200 hover:bg-white/[0.08] transition-colors cursor-pointer"
            >
              <Menu className="w-5 h-5" aria-hidden="true" />
            </button>

            <a
              href="#top"
              onClick={(e) => {
                e.preventDefault();
                onSelectAppView('browse');
              }}
              className="inline-flex items-center gap-2.5 rounded-lg py-1 pr-1 focus-visible:outline-none"
            >
              <span
                aria-hidden="true"
                className="w-8 h-8 rounded-xl bg-gradient-to-br from-[#E11D48] to-[#9F1239] flex items-center justify-center shadow-sm shrink-0"
              >
                <Radio className="w-4 h-4 text-white" />
              </span>
              <span className="font-display text-base sm:text-lg font-bold tracking-tight text-white whitespace-nowrap">
                <span className="hidden min-[390px]:inline">Holochain MoQ</span>
                <span className="min-[390px]:hidden">MoQ</span>
              </span>
            </a>
          </div>

          {/* Center: Global Media Search */}
          <form
            role="search"
            aria-label="Search channels and broadcasts"
            onSubmit={(e) => {
              e.preventDefault();
              onSubmitSearch(searchQuery);
            }}
            className="hidden sm:flex flex-1 max-w-md mx-2"
          >
            <div className="relative w-full">
              <Search
                className="w-4 h-4 text-slate-400 absolute left-3.5 top-1/2 -translate-y-1/2 pointer-events-none"
                aria-hidden="true"
              />
              <input
                type="search"
                value={searchQuery}
                onChange={(e) => onSearchQueryChange(e.target.value)}
                placeholder="Search live channels, creators, categories..."
                aria-label="Search live channels, creators, and categories"
                className="w-full h-10 pl-10 pr-4 text-sm rounded-xl bg-[#13161F] border border-white/[0.12] text-white placeholder:text-slate-400 focus:border-[#60A5FA] transition-colors"
              />
            </div>
          </form>

          {/* Right: Restrained Backend Mode Indicator + Go Live + Avatar */}
          <div className="flex items-center gap-2 shrink-0">
            <button
              type="button"
              onClick={onToggleBackendMode}
              data-testid="backend-mode-btn"
              title={
                isRealBackend
                  ? 'Real Backend mode active (click to switch to Simulation mode)'
                  : 'Simulation mode active (click to switch to Real Backend mode)'
              }
              aria-label={
                isRealBackend
                  ? 'Backend mode: Real Backend. Activate to switch to Simulation.'
                  : 'Backend mode: Simulation. Activate to switch to Real Backend.'
              }
              className={`min-h-[38px] px-2.5 sm:px-3 py-1.5 rounded-full text-xs font-medium inline-flex items-center gap-1.5 border transition-colors cursor-pointer whitespace-nowrap ${
                isRealBackend
                  ? 'bg-emerald-500/12 hover:bg-emerald-500/20 text-emerald-200 border-emerald-500/30'
                  : 'bg-amber-500/12 hover:bg-amber-500/20 text-amber-200 border-amber-500/30'
              }`}
            >
              {isRealBackend ? (
                <>
                  <Server className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                  <span className="hidden md:inline">Real Backend</span>
                  <span className="md:hidden">Real</span>
                </>
              ) : (
                <>
                  <Radio className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                  <span className="hidden md:inline">Simulation</span>
                  <span className="md:hidden">Sim</span>
                </>
              )}
            </button>

            <button
              type="button"
              onClick={() => onSelectAppView('studio')}
              className="hidden sm:inline-flex min-h-[38px] px-3.5 py-1.5 rounded-xl text-xs font-semibold items-center gap-1.5 bg-[#E11D48] hover:bg-[#BE123C] text-white transition-colors cursor-pointer whitespace-nowrap"
            >
              <Video className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
              <span>{isLiveBroadcasting ? 'On Air' : 'Go Live'}</span>
            </button>

            <button
              type="button"
              onClick={onOpenOwnProfile}
              aria-label={`Open ${localProfileName} channel profile`}
              className="min-w-[40px] min-h-[40px] inline-flex items-center justify-center rounded-full hover:ring-2 hover:ring-white/25 transition-all cursor-pointer"
            >
              <ChannelAvatar
                displayName={localProfileName}
                avatarUrl={localAvatarUrl}
                size="sm"
              />
            </button>
          </div>
        </div>
      </header>

      {/* Main Layout: Persistent Desktop Rail + Content Area */}
      <div className="flex-1 flex max-w-[1920px] w-full mx-auto">
        <aside
          aria-label="Primary sidebar navigation"
          className="hidden lg:block w-[248px] shrink-0 bg-[#0E1016] border-r border-white/[0.08] sticky top-16 h-[calc(100vh-4rem)] overflow-y-auto"
        >
          <nav aria-label="Primary navigation" className="h-full">
            {sidebarContent}
          </nav>
        </aside>

        <main
          id="main-content"
          className="flex-1 min-w-0 px-4 sm:px-6 lg:px-8 py-5 sm:py-6 pb-24 md:pb-10"
        >
          {children}
        </main>
      </div>

      {/* Mobile & Tablet Slide-Over Navigation Drawer */}
      {drawerOpen && (
        <div
          ref={drawerRef}
          tabIndex={-1}
          role="dialog"
          aria-modal="true"
          aria-label="Navigation menu"
          className="fixed inset-0 z-50 lg:hidden flex"
        >
          <div
            onClick={() => setDrawerOpen(false)}
            className="fixed inset-0 bg-black/75 backdrop-blur-xs"
            aria-hidden="true"
          />
          <div className="relative z-10 w-[280px] max-w-[85vw] bg-[#0E1016] border-r border-white/[0.1] h-full flex flex-col overflow-y-auto shadow-2xl">
            <div className="h-16 px-4 flex items-center justify-between border-b border-white/[0.08] shrink-0">
              <span className="font-display text-base font-bold text-white">
                Holochain MoQ
              </span>
              <button
                type="button"
                onClick={() => setDrawerOpen(false)}
                aria-label="Close navigation menu"
                className="min-w-[44px] min-h-[44px] inline-flex items-center justify-center rounded-xl text-slate-300 hover:bg-white/[0.08] cursor-pointer"
              >
                <X className="w-5 h-5" aria-hidden="true" />
              </button>
            </div>
            <nav aria-label="Mobile drawer navigation" className="flex-1">
              {sidebarContent}
            </nav>
          </div>
        </div>
      )}

      {/* Mobile Bottom Navigation Bar (< 768px) */}
      <nav
        aria-label="Mobile quick navigation"
        className="md:hidden fixed bottom-0 inset-x-0 z-30 bg-[#0E1016]/95 backdrop-blur-md border-t border-white/[0.1] px-1 py-1"
      >
        <div className="grid grid-cols-5 gap-1">
          {[
            { id: 'browse' as AppView, label: 'Home', icon: Home },
            { id: 'following' as AppView, label: 'Following', icon: Heart },
            { id: 'directory' as AppView, label: 'Browse', icon: Compass },
            { id: 'search' as AppView, label: 'Search', icon: Search },
            { id: 'studio' as AppView, label: 'Studio', icon: Video },
          ].map((item) => {
            const Icon = item.icon;
            const active = appView === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => onSelectAppView(item.id)}
                aria-current={active ? 'page' : undefined}
                className={`min-h-[48px] flex flex-col items-center justify-center gap-0.5 rounded-lg text-[11px] font-medium transition-colors cursor-pointer ${
                  active ? 'text-white bg-white/[0.08]' : 'text-slate-400 hover:text-white'
                }`}
              >
                <Icon
                  className={`w-4 h-4 ${
                    active ? 'text-[#E11D48]' : 'text-slate-400'
                  }`}
                  aria-hidden="true"
                />
                <span>{item.label}</span>
              </button>
            );
          })}
        </div>
      </nav>
    </div>
  );
};
