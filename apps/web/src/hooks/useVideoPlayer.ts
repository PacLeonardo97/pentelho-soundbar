import { useVideoStatus } from "../features/video/hooks";
export const useVideoPlayer = useVideoStatus;
export type VideoModel = ReturnType<typeof useVideoPlayer>;
