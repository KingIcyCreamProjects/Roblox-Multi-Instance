import { create } from "zustand";

export const useReport = create<{ open: boolean }>(() => ({ open: false }));
export const openReport = () => useReport.setState({ open: true });
