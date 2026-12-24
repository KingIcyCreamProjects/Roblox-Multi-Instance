import { LogIn, FolderInput } from "lucide-react";
import { Mark } from "@/components/Mark";
import { Button } from "@/components/ui/Button";
import { Empty } from "@/components/ui/Empty";
import { t } from "@/lib/i18n";

export function EmptyState({
  onSignIn,
  onImport,
}: {
  onSignIn?: () => void;
  onImport?: () => void;
}) {
  return (
    <Empty icon={<Mark size={40} />} title={t("empty.title")} body={t("empty.body")}>
      <Button variant="primary" pill className="text-14" onClick={onSignIn}>
        <LogIn size={16} strokeWidth={1.75} />
        {t("empty.signIn")}
      </Button>
      <Button pill className="text-14" onClick={onImport}>
        <FolderInput size={16} strokeWidth={1.75} />
        {t("empty.import")}
      </Button>
    </Empty>
  );
}
