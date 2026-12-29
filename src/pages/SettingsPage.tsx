import { useState } from "react";
import { BatterySourceForm } from "@/components/settings/BatterySourceForm";
import { PairScreen } from "@/components/remote/PairScreen";
import { PhoneAccessCard } from "@/components/settings/PhoneAccessCard";
import { WhatsAppCard } from "@/components/settings/WhatsAppCard";
import { PhoneAlertsCard, phoneAlertsAvailable } from "@/components/settings/PhoneAlertsCard";
import { PhoneLinkCard } from "@/components/settings/PhoneLinkCard";
import { SetupChecklist } from "@/components/settings/SetupChecklist";
import { TourCard } from "@/components/settings/TourCard";
import { RemindersCard } from "@/components/settings/RemindersCard";
import { AiAutomationBadge, AiProvidersForm } from "@/components/ai/AiProvidersForm";
import { ThisInverterSection, useHomeInverterName } from "@/components/settings/InverterSettings";
import { SettingsCard, SettingsGroup } from "@/components/settings/SettingsCard";
import { LocationForm, NodePathForm, SolarOfThingsForm } from "@/components/settings/SettingsForms";
import { LocalConnectionCard } from "@/components/settings/LocalConnectionCard";
import { WatchPowerAccountCard } from "@/components/settings/WatchPowerAccountCard";
import { SolarAccountRemove } from "@/components/settings/SolarAccountRemove";
import { SectionTitle } from "@/components/automation/shared";
import { GoToAnchor } from "@/components/layout/GoToAnchor";
import { Button } from "@/components/ui/button";
import { useComputerName } from "@/hooks/useComputerName";
import { useLink } from "@/hooks/useLink";
import { useSources } from "@/hooks/useSources";
import { isAndroidApp, isDesktop } from "@/lib/transport";

export function SettingsPage() {
  const [showSolar, setShowSolar] = useState(false);
  const [pairing, setPairing] = useState(false);
  const onItsOwn = useLink().mode === "local";
  const computer = useComputerName();
  const homeName = useHomeInverterName();
  const sources = useSources();
  const solarSource = sources.data?.find((source) => source.kind === "solar_of_things");
  const watchpowerSource = sources.data?.find((source) => source.kind === "watchpower");
  const watchpowerOnly = solarSource?.configured === false && watchpowerSource?.configured === true;

  const solarCard =
    watchpowerOnly && !showSolar ? (
      <SettingsCard
        anchor="settings.solar-of-things"
        onReveal={() => setShowSolar(true)}
        title="Solar of Things"
        description="Only if you also have a Solar of Things inverter. It adds the battery, inverter and automation pages."
      >
        <Button variant="outline" onClick={() => setShowSolar(true)}>
          Set up Solar of Things
        </Button>
      </SettingsCard>
    ) : (
      <SettingsCard
        anchor="settings.solar-of-things"
        title="Solar of Things"
        description={
          <>
            The login for the inverter cloud. The password is kept in the computer's password store, never in a file.
            {isAndroidApp && !onItsOwn
              ? ` This phone keeps a copy from ${computer({ determiner: "the" })} so it can read the inverter when ${computer({ determiner: "the" })} is off.`
              : ""}
          </>
        }
      >
        <SolarOfThingsForm />
        <SolarAccountRemove />
      </SettingsCard>
    );

  if (pairing) {
    return <PairScreen onPaired={() => setPairing(false)} onCancel={() => setPairing(false)} />;
  }

  const computerCard = (
    <SettingsCard
      anchor="settings.computer"
      title="Your computer"
      description="Connect to Solar Hub on your computer to see its automation."
    >
      <Button variant="outline" onClick={() => setPairing(true)}>
        Connect to your computer
      </Button>
    </SettingsCard>
  );

  return (
    <div className="space-y-10">
      <div>
        <h1 className="text-xl font-bold tracking-tight sm:text-2xl">Settings</h1>
        <p className="text-sm text-muted-foreground sm:text-base">
          Settings for the inverter you picked, then for the whole app.
        </p>
      </div>

      <SetupChecklist />

      <ThisInverterSection />

      <SettingsGroup
        eyebrow="All inverters"
        title="Whole app"
        description="Logins, location, AI, reminders and phone access. These stay the same whichever inverter you pick."
      >
        <section className="space-y-4">
          <SectionTitle eyebrow="Logins" title="Where Solar Hub reads your systems" />
          {watchpowerOnly ? (
            <>
              <GoToAnchor id="settings.watchpower">
                <WatchPowerAccountCard />
              </GoToAnchor>
              <GoToAnchor id="settings.local-connection">
                <LocalConnectionCard />
              </GoToAnchor>
              {solarCard}
            </>
          ) : (
            <>
              {solarCard}
              <GoToAnchor id="settings.watchpower">
                <WatchPowerAccountCard />
              </GoToAnchor>
              <GoToAnchor id="settings.local-connection">
                <LocalConnectionCard />
              </GoToAnchor>
            </>
          )}
        </section>

        <section className="space-y-4">
          <SectionTitle eyebrow="Site" title="Where the panels are" />
          <SettingsCard
            anchor="settings.location"
            title="Location"
            description="Used for sunrise, sunset and the weather forecast behind the sun curve."
          >
            <LocationForm showTimeZone={!watchpowerOnly} />
          </SettingsCard>
        </section>

        {solarSource?.configured === false ? null : (
          <section className="space-y-4">
            <SectionTitle eyebrow="Battery" title="Where the battery data comes from" />
            <SettingsCard
              anchor="settings.battery"
              title={`Battery for ${homeName}`}
              description={`Where Solar Hub gets the battery's charge, voltage and current. It belongs to ${homeName}, not to WatchPower inverters.`}
            >
              <BatterySourceForm />
            </SettingsCard>
          </section>
        )}

        {onItsOwn ? (
          <section className="space-y-4">
            <SectionTitle eyebrow="App" title="Your computer" />
            {computerCard}
            <TourCard />
          </section>
        ) : null}

        {watchpowerOnly || onItsOwn ? null : (
          <>
            <section className="space-y-4">
              <SectionTitle eyebrow="Automation" title={`What the automation of ${homeName} plans with`} />
              <SettingsCard
                anchor="settings.ai"
                title="AI providers"
                description={`The automation of ${homeName} asks an AI to check its plans. WatchPower inverters don't use it. Keys are kept in the computer's password store.`}
              >
                <div className="space-y-5">
                  <AiAutomationBadge />
                  <AiProvidersForm />
                </div>
              </SettingsCard>
              {isDesktop ? (
                <SettingsCard anchor="settings.node" title="Node.js" description="The AI runs on Node.js.">
                  <NodePathForm />
                </SettingsCard>
              ) : null}
            </section>

            <section className="space-y-4">
              <SectionTitle eyebrow="App" title="Reminders and phone" />
              <GoToAnchor id="settings.reminders">
                <RemindersCard />
              </GoToAnchor>
              <TourCard />
              {isDesktop ? <WhatsAppCard /> : null}
              {isDesktop ? (
                <GoToAnchor id="settings.phone-access">
                  <PhoneAccessCard />
                </GoToAnchor>
              ) : null}
              {isAndroidApp ? (
                <GoToAnchor id="settings.computer">
                  <PhoneLinkCard />
                </GoToAnchor>
              ) : null}
            </section>
          </>
        )}
        {watchpowerOnly && isAndroidApp && !onItsOwn ? (
          <GoToAnchor id="settings.computer">
            <PhoneLinkCard />
          </GoToAnchor>
        ) : null}
        {phoneAlertsAvailable ? (
          <section className="space-y-4">
            <SectionTitle eyebrow="Phone" title="Alerts on this phone" />
            <GoToAnchor id="settings.phone-alerts">
              <PhoneAlertsCard />
            </GoToAnchor>
            <WhatsAppCard />
          </section>
        ) : null}
      </SettingsGroup>
    </div>
  );
}
