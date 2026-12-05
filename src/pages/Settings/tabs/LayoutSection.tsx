import { useState } from "react";
import { useTranslation } from "react-i18next";
import { LayoutPanelLeft } from "lucide-react";
import { Section } from "../../../components/FormLayout/Section";
import { Row } from "../../../components/FormLayout/Row";
import { SimplePicker } from "../../../components/SimplePicker/SimplePicker";
import {
  DENSITIES,
  SIDEBAR_STYLES,
  getStoredDensity,
  getStoredSidebarStyle,
  setStoredDensity,
  setStoredSidebarStyle,
  type Density,
  type SidebarStyle,
} from "../../../lib/theme";

/** Settings → Appearance → Layout: the spacing of the whole app, and what the sidebar shows. */
export function LayoutSection() {
  const { t } = useTranslation();
  const [density, setDensity] = useState<Density>(getStoredDensity);
  const [sidebarStyle, setSidebarStyle] = useState<SidebarStyle>(getStoredSidebarStyle);

  const densityOptions = DENSITIES.map((value) => ({
    value,
    label: t(`settings.appearance.density.${value}`),
  }));
  const sidebarOptions = SIDEBAR_STYLES.map((value) => ({
    value,
    label: t(`settings.appearance.sidebar.${value}`),
  }));
  // Both buttons fit every label of both, so they are as wide as each other
  const widthLabels = [...densityOptions, ...sidebarOptions].map((option) => option.label);

  const chooseDensity = (next: Density) => {
    setStoredDensity(next);
    setDensity(next);
  };
  const chooseSidebarStyle = (next: SidebarStyle) => {
    setStoredSidebarStyle(next);
    setSidebarStyle(next);
  };

  return (
    <Section title={t("settings.appearance.layout.title")} icon={LayoutPanelLeft}>
      <Row label={t("settings.appearance.density.label")}>
        <SimplePicker
          value={density}
          options={densityOptions}
          onChange={chooseDensity}
          widthLabels={widthLabels}
        />
      </Row>
      <Row label={t("settings.appearance.sidebar.label")}>
        <SimplePicker
          value={sidebarStyle}
          options={sidebarOptions}
          onChange={chooseSidebarStyle}
          widthLabels={widthLabels}
        />
      </Row>
    </Section>
  );
}
