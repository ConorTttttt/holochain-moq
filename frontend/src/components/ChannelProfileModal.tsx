import React, { useState } from 'react';
import { X } from 'lucide-react';
import {
  AVATAR_PRESETS,
  ChannelProfile,
  ChannelSocialLink,
  validateProfileFormInput,
} from '../engine/socialPlane';
import { ChannelAvatar } from './ChannelAvatar';

interface ChannelProfileModalProps {
  profile: ChannelProfile;
  onSave: (patch: {
    displayName: string;
    handle: string;
    bio: string;
    avatarUrl: string | null;
    bannerTagline?: string;
    channelRules?: string[];
    socialLinks?: ChannelSocialLink[];
  }) => void;
  onClose: () => void;
}

export const ChannelProfileModal: React.FC<ChannelProfileModalProps> = ({
  profile,
  onSave,
  onClose,
}) => {
  const [displayName, setDisplayName] = useState(profile.displayName);
  const [handle, setHandle] = useState(profile.handle);
  const [bio, setBio] = useState(profile.bio);
  const [bannerTagline, setBannerTagline] = useState(profile.bannerTagline ?? '');
  const [rulesText, setRulesText] = useState(
    (profile.channelRules ?? []).join('\n')
  );
  const [socialUrl, setSocialUrl] = useState(
    profile.socialLinks?.[0]?.url ?? ''
  );
  const [socialLabel, setSocialLabel] = useState(
    profile.socialLinks?.[0]?.label ?? 'Project Website'
  );
  const [avatarUrl, setAvatarUrl] = useState<string | null>(profile.avatarUrl);
  const [errors, setErrors] = useState<Record<string, string>>({});

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    const links: ChannelSocialLink[] = socialUrl.trim()
      ? [{ label: socialLabel.trim() || 'Link', url: socialUrl.trim() }]
      : [];

    const validation = validateProfileFormInput({
      displayName,
      handle,
      bio,
      socialLinks: links,
    });

    if (!validation.valid) {
      setErrors(validation.errors);
      return;
    }

    setErrors({});
    onSave({
      displayName,
      handle,
      bio,
      avatarUrl,
      bannerTagline,
      channelRules: rulesText
        .split('\n')
        .map((r) => r.trim())
        .filter(Boolean),
      socialLinks: links,
    });
    onClose();
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 backdrop-blur-xs p-4 overflow-y-auto"
      role="dialog"
      aria-modal="true"
      aria-labelledby="channel-profile-modal-title"
    >
      <div className="w-full max-w-lg bg-[#121721] border border-white/15 rounded-xl overflow-hidden shadow-2xl my-auto">
        <div className="flex items-center justify-between px-6 py-4 border-b border-white/10">
          <div>
            <h2
              id="channel-profile-modal-title"
              className="font-display text-base font-semibold text-white"
            >
              Edit Channel Profile
            </h2>
            <p className="text-xs text-slate-400 mt-0.5">
              Durable <code className="font-mono text-slate-300">ChannelProfile</code> fields + clearly marked proposed extensions
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close channel profile modal"
            className="p-1.5 rounded-lg text-slate-400 hover:text-white hover:bg-white/10 transition-colors cursor-pointer"
          >
            <X className="w-4 h-4" aria-hidden="true" />
          </button>
        </div>

        <form onSubmit={handleSubmit} className="p-6 space-y-4 max-h-[82vh] overflow-y-auto">
          {/* Avatar preview + selector */}
          <div className="flex items-center gap-4">
            <ChannelAvatar
              profile={{
                displayName: displayName || profile.displayName,
                avatarUrl,
                avatarInitials:
                  (displayName || profile.displayName)
                    .split(/\s+/)
                    .map((s) => s[0]?.toUpperCase() ?? '')
                    .join('')
                    .slice(0, 2) || profile.avatarInitials,
                avatarAccent: profile.avatarAccent,
              }}
              size="lg"
            />
            <div className="space-y-2 flex-1 min-w-0">
              <div className="text-xs font-medium text-slate-300">Avatar</div>
              <div className="flex flex-wrap items-center gap-2">
                {AVATAR_PRESETS.map((preset) => (
                  <button
                    key={preset.id}
                    type="button"
                    onClick={() => setAvatarUrl(preset.url)}
                    aria-pressed={avatarUrl === preset.url}
                    className={`px-2.5 py-1 text-xs rounded-md border transition-colors whitespace-nowrap cursor-pointer ${
                      avatarUrl === preset.url
                        ? 'bg-blue-600 text-white border-blue-500'
                        : 'bg-[#0B0E14] text-slate-300 border-white/10 hover:border-white/25'
                    }`}
                  >
                    {preset.label}
                  </button>
                ))}
                <button
                  type="button"
                  onClick={() => setAvatarUrl(null)}
                  aria-pressed={avatarUrl === null}
                  className={`px-2.5 py-1 text-xs rounded-md border transition-colors whitespace-nowrap cursor-pointer ${
                    avatarUrl === null
                      ? 'bg-blue-600 text-white border-blue-500'
                      : 'bg-[#0B0E14] text-slate-300 border-white/10 hover:border-white/25'
                  }`}
                >
                  Initials Only
                </button>
              </div>
            </div>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <div>
              <label
                htmlFor="profile-display-name"
                className="block text-xs font-medium text-slate-300 mb-1.5"
              >
                Display Name
              </label>
              <input
                id="profile-display-name"
                type="text"
                value={displayName}
                onChange={(e) => setDisplayName(e.target.value)}
                aria-invalid={Boolean(errors.displayName)}
                className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
              />
              {errors.displayName && (
                <p className="text-[11px] text-red-400 mt-1" role="alert">
                  {errors.displayName}
                </p>
              )}
            </div>

            <div>
              <label
                htmlFor="profile-handle"
                className="block text-xs font-medium text-slate-300 mb-1.5"
              >
                Handle
              </label>
              <input
                id="profile-handle"
                type="text"
                value={handle}
                onChange={(e) => setHandle(e.target.value)}
                aria-invalid={Boolean(errors.handle)}
                className="w-full px-3 py-2 text-sm font-mono bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
              />
              {errors.handle && (
                <p className="text-[11px] text-red-400 mt-1" role="alert">
                  {errors.handle}
                </p>
              )}
            </div>
          </div>

          <div>
            <label
              htmlFor="profile-bio"
              className="block text-xs font-medium text-slate-300 mb-1.5"
            >
              Channel Bio (Durable Social DNA)
            </label>
            <textarea
              id="profile-bio"
              rows={2}
              value={bio}
              onChange={(e) => setBio(e.target.value)}
              className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500 resize-none"
            />
            {errors.bio && (
              <p className="text-[11px] text-red-400 mt-1" role="alert">
                {errors.bio}
              </p>
            )}
          </div>

          <div>
            <label
              htmlFor="profile-banner-tagline"
              className="block text-xs font-medium text-slate-300 mb-1.5"
            >
              Banner Tagline
            </label>
            <input
              id="profile-banner-tagline"
              type="text"
              value={bannerTagline}
              onChange={(e) => setBannerTagline(e.target.value)}
              className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
            />
          </div>

          <div>
            <label
              htmlFor="profile-channel-rules"
              className="block text-xs font-medium text-slate-300 mb-1.5"
            >
              Channel Rules (One per line · Durable Policy)
            </label>
            <textarea
              id="profile-channel-rules"
              rows={3}
              value={rulesText}
              onChange={(e) => setRulesText(e.target.value)}
              className="w-full px-3 py-2 text-xs bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500 resize-none"
            />
          </div>

          <div className="pt-2 border-t border-white/10 space-y-2.5">
            <div className="flex items-center justify-between text-xs">
              <span className="font-medium text-slate-300">Primary Social Link</span>
              <span className="font-mono text-[10px] text-amber-300">
                Proposed Future Extension
              </span>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-3 gap-2">
              <div>
                <label htmlFor="profile-social-label" className="sr-only">
                  Social link label
                </label>
                <input
                  id="profile-social-label"
                  type="text"
                  value={socialLabel}
                  onChange={(e) => setSocialLabel(e.target.value)}
                  placeholder="Label"
                  className="w-full px-3 py-2 text-xs bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
                />
              </div>
              <div className="sm:col-span-2">
                <label htmlFor="profile-social-url" className="sr-only">
                  Social link URL (HTTPS)
                </label>
                <input
                  id="profile-social-url"
                  type="url"
                  value={socialUrl}
                  onChange={(e) => setSocialUrl(e.target.value)}
                  placeholder="https://github.com/..."
                  className="w-full px-3 py-2 text-xs font-mono bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
                />
              </div>
            </div>
            {errors.socialLinks && (
              <p className="text-[11px] text-red-400" role="alert">
                {errors.socialLinks}
              </p>
            )}
          </div>

          <div className="text-[11px] font-mono text-slate-400 break-all bg-[#0B0E14] border border-white/10 rounded-lg px-3 py-2">
            AgentPubKey: {profile.agentPubKey}
          </div>

          <div className="flex items-center justify-end gap-3 pt-2 border-t border-white/10">
            <button
              type="button"
              onClick={onClose}
              className="px-4 py-2 text-xs font-medium text-slate-300 hover:text-white bg-white/[0.06] hover:bg-white/[0.12] rounded-lg transition-colors cursor-pointer"
            >
              Cancel
            </button>
            <button
              type="submit"
              className="px-4 py-2 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors cursor-pointer"
            >
              Save Channel Profile
            </button>
          </div>
        </form>
      </div>
    </div>
  );
};
