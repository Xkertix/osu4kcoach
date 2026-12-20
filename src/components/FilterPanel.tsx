import React from "react";
import { FilterParams, JackType, MusicVibe } from "../types";
import { useI18n } from "../i18n";

interface FilterPanelProps {
  filters: FilterParams;
  lockRanked?: boolean;
  dirty?: boolean;
  onChange: (next: FilterParams) => void;
  onApply: () => void;
}

export const FilterPanel: React.FC<FilterPanelProps> = ({
  filters,
  lockRanked = false,
  dirty = false,
  onChange,
  onApply,
}) => {
  const { t } = useI18n();
  const update = <K extends keyof FilterParams>(key: K, val: FilterParams[K]) => {
    onChange({ ...filters, [key]: val });
  };

  return (
    <div className="filter-panel">
      <div className="filter-field">
        <div className="filter-label">
          <span>{t("filterMapStatus")}</span>
        </div>
        <select
          className="filter-select"
          value={lockRanked ? "ranked" : filters.status}
          disabled={lockRanked}
          onChange={(e) => update("status", e.target.value)}
        >
          <option value="ranked_loved">{t("filterStatusRankedLoved")}</option>
          <option value="ranked">{t("filterStatusRankedOnly")}</option>
          <option value="loved">{t("filterStatusLovedOnly")}</option>
          <option value="unranked">{t("filterStatusUnranked")}</option>
          <option value="all">{t("filterStatusAll")}</option>
        </select>
      </div>

      <div className="filter-field">
        <div className="filter-label">
          <span>{t("filterMusicVibe")}</span>
        </div>
        <select
          className="filter-select"
          value={filters.music_vibe}
          onChange={(e) => update("music_vibe", e.target.value as MusicVibe)}
        >
          <option value="all">{t("filterVibeAll")}</option>
          <option value="electronic">{t("filterVibeElectronic")}</option>
          <option value="anime">{t("filterVibeAnime")}</option>
          <option value="rock">{t("filterVibeRock")}</option>
          <option value="instrumental">{t("filterVibeInstrumental")}</option>
        </select>
      </div>

      <div className="filter-field">
        <div className="filter-label">
          <span>{t("filterJackSubtype")}</span>
        </div>
        <select
          className="filter-select"
          value={filters.jack_type}
          onChange={(e) => {
            const jt = e.target.value as JackType;
            onChange({
              ...filters,
              jack_type: jt,
              style: jt !== "all" ? "Jack" : filters.style,
            });
          }}
        >
          <option value="all">{t("filterJackAll")}</option>
          <option value="chordjack">{t("filterJackChord")}</option>
          <option value="speedjack">{t("filterJackSpeed")}</option>
        </select>
      </div>

      <div className="filter-field">
        <div className="filter-label">
          <span>{t("filterBpmRange")}</span>
          <span>
            {filters.bpm_min} – {filters.bpm_max}
          </span>
        </div>
        <div className="range-row">
          <input
            type="number"
            className="filter-input"
            min={60}
            max={350}
            value={filters.bpm_min}
            onChange={(e) => update("bpm_min", Number(e.target.value) || 60)}
          />
          <span style={{ color: "var(--text-dim)" }}>–</span>
          <input
            type="number"
            className="filter-input"
            min={60}
            max={400}
            value={filters.bpm_max}
            onChange={(e) => update("bpm_max", Number(e.target.value) || 300)}
          />
        </div>
      </div>

      <div className="filter-field">
        <div className="filter-label">
          <span>{t("filterLengthSec")}</span>
          <span>
            {filters.length_min}s – {filters.length_max}s
          </span>
        </div>
        <div className="range-row">
          <input
            type="number"
            className="filter-input"
            min={20}
            max={600}
            value={filters.length_min}
            onChange={(e) => update("length_min", Number(e.target.value) || 60)}
          />
          <span style={{ color: "var(--text-dim)" }}>–</span>
          <input
            type="number"
            className="filter-input"
            min={30}
            max={900}
            value={filters.length_max}
            onChange={(e) => update("length_max", Number(e.target.value) || 260)}
          />
        </div>
      </div>

      <div className="filter-field">
        <div className="filter-label">
          <span>{t("filterLnRange")}</span>
          <strong>
            {filters.min_ln_percent}% – {filters.max_ln_percent}%
          </strong>
        </div>
        <div className="range-row">
          <input
            type="range"
            min={0}
            max={90}
            step={5}
            value={filters.min_ln_percent}
            onChange={(e) => {
              const v = Number(e.target.value);
              onChange({
                ...filters,
                min_ln_percent: v,
                max_ln_percent: Math.max(v, filters.max_ln_percent),
              });
            }}
            title={t("filterMinLnTitle")}
          />
          <input
            type="range"
            min={0}
            max={100}
            step={5}
            value={filters.max_ln_percent}
            onChange={(e) => {
              const v = Number(e.target.value);
              onChange({
                ...filters,
                max_ln_percent: v,
                min_ln_percent: Math.min(filters.min_ln_percent, v),
              });
            }}
            title={t("filterMaxLnTitle")}
          />
        </div>
      </div>

      <div className="filter-field">
        <div className="filter-label">
          <span>{t("filterChordjackDensity")}</span>
          <strong>
            {filters.min_chordjack} – {filters.max_chordjack}
          </strong>
        </div>
        <div className="range-row">
          <input
            type="range"
            min={0}
            max={80}
            step={5}
            value={filters.min_chordjack}
            onChange={(e) => {
              const v = Number(e.target.value);
              onChange({
                ...filters,
                min_chordjack: v,
                max_chordjack: Math.max(v, filters.max_chordjack),
              });
            }}
            title={t("filterMinCjTitle")}
          />
          <input
            type="range"
            min={10}
            max={100}
            step={5}
            value={filters.max_chordjack}
            onChange={(e) => {
              const v = Number(e.target.value);
              onChange({
                ...filters,
                max_chordjack: v,
                min_chordjack: Math.min(filters.min_chordjack, v),
              });
            }}
            title={t("filterMaxCjTitle")}
          />
        </div>
      </div>

      <div
        className="filter-field"
        style={{
          gridColumn: "1 / -1",
          flexDirection: "row",
          alignItems: "center",
          justifyContent: "space-between",
          flexWrap: "wrap",
          gap: 12,
        }}
      >
        <label className="checkbox-row" style={{ paddingTop: 0 }}>
          <input
            type="checkbox"
            className="dark-checkbox"
            checked={filters.only_popular}
            onChange={(e) => update("only_popular", e.target.checked)}
          />
          <span>{t("filterOnlyPopular")}</span>
        </label>

        <button
          type="button"
          className={dirty ? "btn-primary" : "btn-secondary"}
          onClick={onApply}
        >
          {t("applyFiltersBtn")}
        </button>
      </div>
    </div>
  );
};
