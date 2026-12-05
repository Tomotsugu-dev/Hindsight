import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Rows3 } from "lucide-react";
import { Section } from "../../../components/FormLayout/Section";
import { Row } from "../../../components/FormLayout/Row";
import { SimplePicker } from "../../../components/SimplePicker/SimplePicker";
import { DENSITIES, getStoredDensity, setStoredDensity, type Density } from "../../../lib/theme";

/** Settings → Appearance → Density: picks comfortable or compact spacing for the whole app. */
export function DensitySection() {
  const { t } = useTranslation();
  const [density, setDensity] = useState<Density>(getStoredDensity);

  const options = DENSITIES.map((value) => ({
    value,
    label: t(`settings.appearance.density.${value}`),
  }));

  const choose = (next: Density) => {
    setStoredDensity(next);
    setDensity(next);
  };

  return (
    <Section title={t("settings.appearance.density.title")} icon={Rows3}>
      <Row label={t("settings.appearance.density.label")}>
        <SimplePicker value={density} options={options} onChange={choose} />
      </Row>
    </Section>
  );
}
