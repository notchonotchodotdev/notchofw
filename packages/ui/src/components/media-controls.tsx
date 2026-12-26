/** @jsxImportSource @notcho/sdk */
import { Button, type Child, Icon, Image, Slider, Stack, Text } from "@notcho/sdk";
import type { LayoutProps } from "../layout.ts";
import { useTheme } from "../provider.tsx";

export interface MediaControlsProps extends LayoutProps {
  title: string;
  /** The artist or show, under the title. */
  subtitle?: string;
  /** The cover's `src`: a package path or an `https:` URL the plugin may fetch. A music note stands in without one. */
  artwork?: string;
  playing: boolean;
  onPlayPause: () => void;
  /** The skip buttons show only with their handler. */
  onNext?: () => void;
  onPrevious?: () => void;
  /** Where it is, in seconds; held within the duration, and 0 when it isn't a finite number. */
  position?: number;
  /** The length, in seconds; the scrubber shows only for a finite one above 0 (not a live stream's `Infinity`). */
  duration?: number;
  /** Called with the position the user let the scrubber go at. */
  onSeek?: (position: number) => void;
}

/** What's playing: the artwork, the title, play or pause and skip, and a scrubber (expanded slot only). */
export function MediaControls({
  title,
  subtitle,
  artwork,
  playing,
  onPlayPause,
  onNext,
  onPrevious,
  position = 0,
  duration = 0,
  onSeek,
  ...layout
}: MediaControlsProps): Child {
  const t = useTheme();
  const cover = t.size.control.md + t.space.md;
  return (
    <Stack spacing={t.space.md} {...layout}>
      <Stack direction="row" spacing={t.space.md} align="center">
        {artwork === undefined ? (
          <Stack
            width={cover}
            height={cover}
            radius={t.radius.sm}
            background={t.colors.surfaceRaised}
            align="center"
            justify="center"
          >
            <Icon name="music" size={t.size.icon.md} color={t.colors.muted} accessibilityHidden />
          </Stack>
        ) : (
          <Image src={artwork} width={cover} height={cover} fit="cover" radius={t.radius.sm} />
        )}
        <Stack spacing={t.space.xs} grow={1}>
          {/* Scrolls when too long on a core with marquee; an older one drops it, and `lines` keeps it to one line. */}
          <Text
            value={title}
            style={t.text.body.style}
            weight={t.text.label.weight}
            color={t.colors.foreground}
            marquee
            lines={1}
          />
          {subtitle !== undefined && (
            <Text value={subtitle} style={t.text.caption.style} color={t.colors.muted} lines={1} />
          )}
        </Stack>
      </Stack>
      <Stack direction="row" spacing={t.space.md} align="center" justify="center">
        {onPrevious && <Button icon="skip-back" accessibilityLabel="Previous" variant="plain" onPress={onPrevious} />}
        <Button
          icon={playing ? "pause" : "play"}
          accessibilityLabel={playing ? "Pause" : "Play"}
          variant="plain"
          onPress={onPlayPause}
        />
        {onNext && <Button icon="skip-forward" accessibilityLabel="Next" variant="plain" onPress={onNext} />}
      </Stack>
      {/* JSON sends NaN and Infinity as null, which the core refuses. */}
      {Number.isFinite(duration) && duration > 0 && (
        <Slider
          value={Number.isFinite(position) ? Math.min(duration, Math.max(0, position)) : 0}
          min={0}
          max={duration}
          accessibilityLabel="Position"
          {...(onSeek && { onCommit: onSeek })}
        />
      )}
    </Stack>
  );
}
