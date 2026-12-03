import { useModalFocus } from './ui/useModalFocus';
import React, { useEffect, useRef, useState } from 'react';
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
  const firstInputRef = useRef<HTMLInputElement | null>(null);
  const errorSummaryRef = useRef<HTMLDivElement | null>(null);

  const dialogRef = useRef<HTMLDivElement>(null);
  useModalFocus(dialogRef, true);

  // Focus first input on open and close cleanly on Escape
  useEffect(() => {

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [onClose]);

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
      window.setTimeout(() => errorSummaryRef.current?.focus(), 0);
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

  const errorEntries = Object.entries(errors);

  return (
    <div
      ref={dialogRef}
      tabIndex={-1}
      role="dialog"
      aria-modal="true"
      aria-labelledby="channel-profile-modal-title"
      className="fixed inset-0 z-50 flex items-center justify-center p-4"
    >
      <div
        onClick={onClose}
        className="fixed inset-0 bg-black/75 backdrop-blur-xs"
        aria-hidden="true"
      />
      <div className="relative z-10 w-full max-w-lg max-h-[90vh] overflow-y-auto rounded-2xl bg-[#13161F] border border-white/[0.14] shadow-2xl">
        <div className="sticky top-0 z-10 px-6 py-4 bg-[#13161F] border-b border-white/[0.08] flex items-center justify-between gap-3">
          <h2
            id="channel-profile-modal-title"
            className="font-display text-lg font-bold text-white"
          >
            Edit Channel Profile
          </h2>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close edit channel profile dialog"
            className="min-w-[44px] min-h-[44px] inline-flex items-center justify-center rounded-xl text-slate-300 hover:text-white hover:bg-white/[0.08] cursor-pointer"
          >
            <X className="w-5 h-5" aria-hidden="true" />
          </button>
        </div>

        <form onSubmit={handleSubmit} noValidate className="p-6 space-y-5">
          {errorEntries.length > 0 && (
            <div
              ref={errorSummaryRef}
              tabIndex={-1}
              role="alert"
              className="p-3.5 rounded-xl bg-red-500/12 border border-red-500/35 text-xs text-red-200 space-y-1"
            >
              <p className="font-semibold text-red-100">
                Please fix {errorEntries.length} validation error
                {errorEntries.length === 1 ? '' : 's'}:
              </p>
              <ul className="list-disc pl-4 space-y-0.5">
                {errorEntries.map(([field, msg]) => (
                  <li key={field}>{msg}</li>
                ))}
              </ul>
            </div>
          )}

          {/* Avatar Picker */}
          <div className="flex items-center gap-4">
            <ChannelAvatar
              displayName={displayName || profile.displayName}
              avatarUrl={avatarUrl}
              size="xl"
            />
            <div className="space-y-2 flex-1 min-w-0">
              <p className="text-xs font-medium text-slate-200">Channel Avatar</p>
              <div className="flex flex-wrap gap-2">
                {AVATAR_PRESETS.map((preset) => (
                  <button
                    key={preset.label}
                    type="button"
                    onClick={() => setAvatarUrl(preset.url)}
                    aria-pressed={avatarUrl === preset.url}
                    className={`min-h-[36px] px-3 py-1 rounded-lg text-xs font-medium border transition-colors cursor-pointer ${
                      avatarUrl === preset.url
                        ? 'bg-blue-500/20 text-white border-blue-400'
                        : 'bg-[#0A0B0F] text-slate-300 border-white/10 hover:border-white/25'
                    }`}
                  >
                    {preset.label}
                  </button>
                ))}
              </div>
            </div>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <div className="space-y-1.5">
              <label
                htmlFor="profile-display-name"
                className="block text-xs font-medium text-slate-200"
              >
                Display Name
              </label>
              <input
                ref={firstInputRef}
                id="profile-display-name"
                type="text"
                value={displayName}
                onChange={(e) => setDisplayName(e.target.value)}
                aria-invalid={Boolean(errors.displayName)}
                className="w-full min-h-[44px] px-3.5 text-sm rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
              />
              {errors.displayName && (
                <p className="text-xs text-red-300">{errors.displayName}</p>
              )}
            </div>

            <div className="space-y-1.5">
              <label
                htmlFor="profile-handle"
                className="block text-xs font-medium text-slate-200"
              >
                Handle
              </label>
              <input
                id="profile-handle"
                type="text"
                value={handle}
                onChange={(e) => setHandle(e.target.value)}
                aria-invalid={Boolean(errors.handle)}
                className="w-full min-h-[44px] px-3.5 text-sm font-mono rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
              />
              {errors.handle && (
                <p className="text-xs text-red-300">{errors.handle}</p>
              )}
            </div>
          </div>

          <div className="space-y-1.5">
            <label
              htmlFor="profile-bio"
              className="block text-xs font-medium text-slate-200"
            >
              Biography
            </label>
            <textarea
              id="profile-bio"
              rows={3}
              value={bio}
              onChange={(e) => setBio(e.target.value)}
              aria-invalid={Boolean(errors.bio)}
              className="w-full p-3.5 text-sm rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
            />
            {errors.bio && <p className="text-xs text-red-300">{errors.bio}</p>}
          </div>

          <div className="space-y-1.5">
            <label
              htmlFor="profile-tagline"
              className="block text-xs font-medium text-slate-200"
            >
              Banner Tagline (optional)
            </label>
            <input
              id="profile-tagline"
              type="text"
              value={bannerTagline}
              onChange={(e) => setBannerTagline(e.target.value)}
              className="w-full min-h-[44px] px-3.5 text-sm rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
            />
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
            <div className="space-y-1.5">
              <label
                htmlFor="profile-link-label"
                className="block text-xs font-medium text-slate-200"
              >
                Link Label
              </label>
              <input
                id="profile-link-label"
                type="text"
                value={socialLabel}
                onChange={(e) => setSocialLabel(e.target.value)}
                className="w-full min-h-[44px] px-3.5 text-sm rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
              />
            </div>

            <div className="space-y-1.5">
              <label
                htmlFor="profile-link-url"
                className="block text-xs font-medium text-slate-200"
              >
                Website URL (https://)
              </label>
              <input
                id="profile-link-url"
                type="url"
                value={socialUrl}
                onChange={(e) => setSocialUrl(e.target.value)}
                aria-invalid={Boolean(errors.socialLinks)}
                placeholder="https://example.org"
                className="w-full min-h-[44px] px-3.5 text-sm rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white placeholder:text-slate-500"
              />
              {errors.socialLinks && (
                <p className="text-xs text-red-300">{errors.socialLinks}</p>
              )}
            </div>
          </div>

          <div className="space-y-1.5">
            <label
              htmlFor="profile-rules"
              className="block text-xs font-medium text-slate-200"
            >
              Channel Guidelines (one per line)
            </label>
            <textarea
              id="profile-rules"
              rows={3}
              value={rulesText}
              onChange={(e) => setRulesText(e.target.value)}
              className="w-full p-3.5 text-sm rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
            />
          </div>

          <div className="pt-3 border-t border-white/[0.08] flex items-center justify-end gap-3">
            <button
              type="button"
              onClick={onClose}
              className="min-h-[44px] px-4 py-2 rounded-xl text-sm font-medium text-slate-200 bg-white/[0.06] hover:bg-white/[0.12] cursor-pointer"
            >
              Cancel
            </button>
            <button
              type="submit"
              className="min-h-[44px] px-5 py-2 rounded-xl text-sm font-semibold text-white bg-[#E11D48] hover:bg-[#BE123C] cursor-pointer"
            >
              Save Profile
            </button>
          </div>
        </form>
      </div>
    </div>
  );
};
