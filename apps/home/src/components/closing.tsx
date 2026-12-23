import { GITHUB } from "@orbe/brand/links";
import { Picture } from "@orbe/brand/picture";
import { CLOSING, HERO } from "../lib/orbe";
import { PillLink } from "./controls";
import { Lead, Title } from "./section";

export function Closing() {
  return (
    <div className="mx-auto mt-[92px] mb-[50px] max-w-[1280px] px-4 lg:mt-[150px] lg:mb-[90px] lg:px-12">
      <section className="relative h-[470px] overflow-hidden rounded-[28px] bg-screen text-screen-foreground shadow-[0_0_0_1px_var(--border)] lg:h-[440px] lg:rounded-[36px]">
        <Picture
          alt={CLOSING.picture}
          className="absolute top-[247px] left-[calc(50%-237px)] w-[488px] max-w-none [mask-image:linear-gradient(transparent_6%,#000_20%)] lg:-top-[25px] lg:-right-[114px] lg:left-auto lg:w-[845px] lg:[mask-composite:intersect] lg:[mask-image:linear-gradient(90deg,transparent,#000_22%),linear-gradient(#000_81%,transparent)]"
          height={550}
          src="/home/ring.webp"
          width={1040}
        />
        <div className="absolute top-10 right-5 left-[26px] lg:top-28 lg:right-auto lg:left-16">
          <Title className="max-w-[480px] font-[650] text-[38px] leading-[1.03] tracking-[-0.04em] lg:text-[54px]">
            {CLOSING.title}
          </Title>
          <Lead className="mt-3.5 mb-[26px] text-lg text-screen-muted">{CLOSING.lead}</Lead>
          <div className="flex flex-wrap gap-3">
            <PillLink
              className="bg-screen-foreground text-screen max-lg:px-4 max-lg:py-3 max-lg:text-[15px]"
              href={GITHUB}
              look="solid"
            >
              {CLOSING.star}
            </PillLink>
            <PillLink className="max-lg:px-4 max-lg:py-3 max-lg:text-[15px]" href="#start" look="line">
              {HERO.start}
            </PillLink>
          </div>
        </div>
      </section>
    </div>
  );
}
