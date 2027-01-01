import { useEffect, useState } from "react";
import {
  Button,
  Card,
  InteractionTag,
  InteractionTagPrimary,
  InteractionTagSecondary,
  MessageBar,
  MessageBarBody,
  Radio,
  RadioGroup,
  Select,
  Switch,
  TagGroup,
  Text,
  makeStyles,
  mergeClasses,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";
import { Add16Regular } from "@fluentui/react-icons";
import * as ipc from "../../ipc";
import { shortPathLabel } from "../../lib/format";
import type { Settings } from "../../types";

export type ThemePreference = "system" | "light" | "dark";

const useStyles = makeStyles({
  root: {
    flex: 1,
    overflowY: "auto",
    paddingTop: tokens.spacingVerticalXXL,
    paddingBottom: tokens.spacingVerticalXXL,
    paddingLeft: tokens.spacingHorizontalXXXL,
    paddingRight: tokens.spacingHorizontalXXXL,
  },
  column: {
    maxWidth: "820px",
    marginLeft: "auto",
    marginRight: "auto",
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalM,
  },
  title: {
    ...typographyStyles.title3,
    fontFamily: '"Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif',
  },
  sectionLabel: {
    ...typographyStyles.body1Strong,
    marginTop: tokens.spacingVerticalS,
  },
  card: {
    paddingTop: tokens.spacingVerticalL,
    paddingBottom: tokens.spacingVerticalL,
    paddingLeft: tokens.spacingHorizontalL,
    paddingRight: tokens.spacingHorizontalL,
  },
  row: {
    display: "flex",
    alignItems: "flex-start",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalXXL,
  },
  rowText: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXXS,
  },
  rowHint: {
    color: tokens.colorNeutralForeground2,
  },
  cleanerCard: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalL,
  },
  foldersRow: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalS,
  },
  tagGroup: {
    flexWrap: "wrap",
    rowGap: tokens.spacingVerticalXS,
  },
});

export interface SettingsPageProps {
  theme: ThemePreference;
  onThemeChange: (theme: ThemePreference) => void;
}

export function SettingsPage({ theme, onThemeChange }: SettingsPageProps) {
  const styles = useStyles();
  const [cleanerSettings, setCleanerSettings] = useState<Settings | null>(null);
  const [cleanerBusy, setCleanerBusy] = useState(false);
  const [cleanerError, setCleanerError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    ipc
      .cleanerSettings()
      .then((s) => {
        if (!cancelled) setCleanerSettings(s);
      })
      .catch((err) => {
        if (!cancelled) setCleanerError(String(err));
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const cleanerDisabled = cleanerSettings === null || cleanerBusy;

  const saveCleanerSettings = async (next: Settings) => {
    setCleanerBusy(true);
    setCleanerError(null);
    try {
      await ipc.cleanerSaveSettings(next);
      setCleanerSettings(next);
    } catch (err) {
      setCleanerError(String(err));
    } finally {
      setCleanerBusy(false);
    }
  };

  const handleAddDevRoot = async () => {
    if (!cleanerSettings || cleanerBusy) return;
    setCleanerError(null);
    try {
      const raw = await ipc.pickFolder();
      if (!raw) return;
      const normalized = await ipc.validateTarget(raw, true);
      // The app stays usable behind the picker, so settings may have changed since it opened.
      const fresh = await ipc.cleanerSettings();
      if (fresh.devRoots.includes(normalized)) return;
      await saveCleanerSettings({
        ...fresh,
        devRoots: [...fresh.devRoots, normalized],
      });
    } catch (err) {
      setCleanerError(String(err));
    }
  };

  return (
    <div className={styles.root}>
      <div className={styles.column}>
        <Text as="h1" className={styles.title}>
          Settings
        </Text>

        <Text as="h2" className={styles.sectionLabel}>
          Appearance
        </Text>
        <Card appearance="outline" className={styles.card}>
          <div className={styles.row}>
            <div className={styles.rowText}>
              <Text id="app-theme-label" weight="semibold">
                App theme
              </Text>
              <Text size={200} className={styles.rowHint}>
                Choose light or dark, or match your Windows setting.
              </Text>
            </div>
            <RadioGroup
              aria-labelledby="app-theme-label"
              value={theme}
              onChange={(_ev, data) => onThemeChange(data.value as ThemePreference)}
            >
              <Radio value="light" label="Light" />
              <Radio value="dark" label="Dark" />
              <Radio value="system" label="Use system setting" />
            </RadioGroup>
          </div>
        </Card>

        <Text as="h2" className={styles.sectionLabel}>
          Cleaner
        </Text>
        <Card
          appearance="outline"
          className={mergeClasses(styles.card, styles.cleanerCard)}
        >
          {cleanerError && (
            <MessageBar intent="error">
              <MessageBarBody>{cleanerError}</MessageBarBody>
            </MessageBar>
          )}

          <div className={styles.row}>
            <div className={styles.rowText}>
              <Text id="cleaner-dev-caches-label" weight="semibold">
                Package caches
              </Text>
              <Text size={200} className={styles.rowHint}>
                Include npm, pip, Cargo, pnpm, uv, NuGet, Gradle, Go,
                Playwright, Hugging Face and Ollama caches in Cleaner scans.
              </Text>
            </div>
            <Switch
              aria-labelledby="cleaner-dev-caches-label"
              checked={cleanerSettings?.devCaches ?? false}
              disabled={cleanerDisabled}
              onChange={(_ev, data) => {
                if (!cleanerSettings) return;
                void saveCleanerSettings({
                  ...cleanerSettings,
                  devCaches: data.checked,
                });
              }}
            />
          </div>

          <div className={styles.row}>
            <div className={styles.rowText}>
              <Text id="cleaner-docker-label" weight="semibold">
                Docker
              </Text>
              <Text size={200} className={styles.rowHint}>
                Include unused Docker data in Cleaner scans. Your volumes are
                kept.
              </Text>
            </div>
            <Switch
              aria-labelledby="cleaner-docker-label"
              checked={cleanerSettings?.docker ?? false}
              disabled={cleanerDisabled}
              onChange={(_ev, data) => {
                if (!cleanerSettings) return;
                void saveCleanerSettings({
                  ...cleanerSettings,
                  docker: data.checked,
                });
              }}
            />
          </div>

          <div className={styles.foldersRow}>
            <div className={styles.row}>
              <div className={styles.rowText}>
                <Text id="cleaner-dev-roots-label" weight="semibold">
                  Project folders
                </Text>
                <Text size={200} className={styles.rowHint}>
                  Look for build folders such as node_modules and target in
                  these folders.
                </Text>
              </div>
              <Button
                size="small"
                appearance="subtle"
                icon={<Add16Regular />}
                disabled={cleanerDisabled}
                onClick={() => void handleAddDevRoot()}
              >
                Add project folder
              </Button>
            </div>

            {cleanerSettings && cleanerSettings.devRoots.length > 0 && (
              <TagGroup
                className={styles.tagGroup}
                aria-label="Project folders"
                onDismiss={(_ev, data) => {
                  if (cleanerDisabled) return;
                  void saveCleanerSettings({
                    ...cleanerSettings,
                    devRoots: cleanerSettings.devRoots.filter(
                      (r) => r !== data.value
                    ),
                  });
                }}
              >
                {cleanerSettings.devRoots.map((root) => (
                  <InteractionTag key={root} value={root} size="small">
                    <InteractionTagPrimary hasSecondaryAction title={root}>
                      {shortPathLabel(root)}
                    </InteractionTagPrimary>
                    <InteractionTagSecondary
                      disabled={cleanerDisabled}
                      aria-label={`Remove ${root}`}
                    />
                  </InteractionTag>
                ))}
              </TagGroup>
            )}
          </div>

          <div className={styles.row}>
            <div className={styles.rowText}>
              <Text id="cleaner-dev-min-age-label" weight="semibold">
                Skip recent projects
              </Text>
              <Text size={200} className={styles.rowHint}>
                Leaves build folders unticked when their project changed
                recently.
              </Text>
            </div>
            <Select
              aria-labelledby="cleaner-dev-min-age-label"
              value={String(cleanerSettings?.devMinAgeDays ?? 0)}
              disabled={cleanerDisabled}
              onChange={(_ev, data) => {
                if (!cleanerSettings) return;
                void saveCleanerSettings({
                  ...cleanerSettings,
                  devMinAgeDays: Number(data.value),
                });
              }}
            >
              <option value="0">Off</option>
              <option value="7">7 days</option>
              <option value="14">14 days</option>
              <option value="30">30 days</option>
              <option value="90">90 days</option>
              {cleanerSettings &&
                cleanerSettings.devMinAgeDays > 0 &&
                ![7, 14, 30, 90].includes(cleanerSettings.devMinAgeDays) && (
                  <option value={String(cleanerSettings.devMinAgeDays)}>
                    {cleanerSettings.devMinAgeDays} days
                  </option>
                )}
            </Select>
          </div>

          <Text size={200} className={styles.rowHint}>
            Changes apply to your next scan.
          </Text>
        </Card>
      </div>
    </div>
  );
}
