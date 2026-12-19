import { useState } from "react";
import { Mappings } from "./Mappings";
import { Repositories } from "./Repositories";
import { languageMenu } from "./models";
import { Group, PageHead, Row, Scroll, SubPages } from "./ui";
import {
  activeProfile,
  withRepositories,
  type Cleanup,
  type Settings,
  type View,
} from "./types";

export const VOCABULARY_TABS = [
  "Mappings",
  "Repositories",
  "Cleanup words",
] as const;
export type VocabularyTab = (typeof VOCABULARY_TABS)[number];

export function Vocabulary({
  tab,
  onTab,
  view,
  draft,
  onChange,
  refreshing,
  onChoose,
  onRefresh,
}: {
  tab: VocabularyTab;
  onTab: (tab: VocabularyTab) => void;
  view: View;
  /** The draft settings; changes wait for Save changes. */
  draft: Settings;
  onChange: (settings: Settings) => void;
  refreshing: boolean;
  /** Opens the folder picker that adds a repository. */
  onChoose: () => void;
  onRefresh: () => void;
}) {
  return (
    <>
      <PageHead title="Vocabulary">
        <SubPages
          label="Vocabulary pages"
          names={VOCABULARY_TABS}
          value={tab}
          onChange={onTab}
        />
      </PageHead>
      {tab === "Mappings" && (
        <Mappings
          mappings={draft.mappings}
          repositories={draft.repositories}
          onChange={(mappings) => onChange({ ...draft, mappings })}
        />
      )}
      {tab === "Repositories" && (
        <Repositories
          repositories={draft.repositories}
          indexes={view.indexes}
          refreshing={refreshing}
          onChange={(repositories) =>
            onChange(withRepositories(draft, repositories))
          }
          onChoose={onChoose}
          onRefresh={onRefresh}
        />
      )}
      {tab === "Cleanup words" && (
        <CleanupWords view={view} draft={draft} onChange={onChange} />
      )}
    </>
  );
}

function CleanupWords({
  view,
  draft,
  onChange,
}: Pick<Parameters<typeof Vocabulary>[0], "view" | "draft" | "onChange">) {
  const spoken = activeProfile(draft).language;
  const [language, setLanguage] = useState(spoken === "auto" ? "en" : spoken);
  const cleanup = draft.cleanup;
  const updateCleanup = (patch: Partial<Cleanup>) =>
    onChange({ ...draft, cleanup: { ...cleanup, ...patch } });
  return (
    <>
      <Scroll>
        <Group title="Basic cleanup">
          <Row title="Language">
            <select
              aria-label="Language"
              value={language}
              onChange={(e) => setLanguage(e.target.value)}
            >
              {languageMenu(view.languages).map((l) => (
                <option key={l.code} value={l.code}>
                  {l.name}
                </option>
              ))}
            </select>
          </Row>
          <Row
            title="Hesitation tokens"
            note="Separate words with commas. Leave blank to remove nothing. Auto-detect removes none."
          >
            <input
              aria-label="Hesitation tokens"
              value={(cleanup.fillers[language] ?? []).join(",")}
              onChange={(e) =>
                updateCleanup({
                  fillers: {
                    ...cleanup.fillers,
                    [language]: e.target.value.split(","),
                  },
                })
              }
            />
          </Row>
        </Group>
        <Group title="All languages">
          <Row
            title="Excluded literal terms"
            note="Conch keeps these terms as dictated. Separate them with commas."
          >
            <input
              aria-label="Excluded literal terms"
              value={cleanup.excluded.join(",")}
              onChange={(e) =>
                updateCleanup({ excluded: e.target.value.split(",") })
              }
            />
          </Row>
        </Group>
      </Scroll>
    </>
  );
}
