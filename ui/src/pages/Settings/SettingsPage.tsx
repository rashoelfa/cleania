import {
  Card,
  Radio,
  RadioGroup,
  Text,
  makeStyles,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";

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
});

export interface SettingsPageProps {
  theme: ThemePreference;
  onThemeChange: (theme: ThemePreference) => void;
}

export function SettingsPage({ theme, onThemeChange }: SettingsPageProps) {
  const styles = useStyles();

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
      </div>
    </div>
  );
}
