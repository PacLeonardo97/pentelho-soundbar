// Auto-generated from Utoipa OpenAPI specification. Do not edit manually.
// Regenerate via: npm run openapi:generate

export interface components {
  schemas: {
    ActionTemplateSpec: {
      action: string;
      defaultTemplate: string;
      exampleContext: components["schemas"]["ResolvedActionContext"];
      examplePreview: string;
      variables: string[];
    };
    ActivityConfigResponse: {
      clientId?: string | null;
      enabled: boolean;
    };
    ActivityScope: {
      channelId: string;
      guildId: string;
      instanceId: string;
    };
    ActivitySessionResponse: {
      active: boolean;
      bitrateKbps: number;
      duration?: number | null;
      fps: number;
      position: number;
      resolution: string;
      serverMetrics?: components["schemas"]["WebmStreamMetrics"] | null;
      sessionId?: string | null;
      state: string;
      streamUrl?: string | null;
      title?: string | null;
      viewers: number;
    };
    ActivityTokenExchangeRequest: {
      channelId: string;
      code: string;
      guildId: string;
      instanceId: string;
    };
    ActivityTokenExchangeResponse: {
      accessToken: string;
      expiresIn: number;
      scope: components["schemas"]["ActivityScope"];
      user: components["schemas"]["ActivityViewerUser"];
      viewerToken: string;
    };
    ActivityTokenRefreshResponse: {
      expiresIn: number;
      viewerToken: string;
    };
    ActivityViewerUser: {
      id: string;
      username: string;
    };
    AdapterVolumeMap: {
      discord: number;
      teamspeak: number;
      web: number;
    };
    ApplicationSettings: {
      botName: string;
      channel: string;
      musicEnabled: boolean;
      musicVolume: number;
      prefix: string;
      spotifyEnabled: boolean;
      spotifyMarket: string;
      torrentEnabled: boolean;
      ttsEnabled: boolean;
      ttsLanguage: string;
      ttsProvider: string;
      videoEnabled: boolean;
      videoLocalEnabled: boolean;
      videoMaxStorageSizeGb: number;
      videoYoutubeEnabled: boolean;
      volume: number;
      youtubeEnabled: boolean;
      youtubeMusicEnabled: boolean;
    };
    AudioSource: {
      channel_id?: string | null;
      client_id: number;
      kind: "team_speak";
      user_uid?: string | null;
    } | {
      kind: "browser";
      session_id: string;
      user_id: string;
    } | {
      kind: "http_upload";
      request_id: string;
    } | {
      kind: "test_fixture";
      label: string;
    };
    AuthUserResponse: {
      id: number;
      role: string;
      username: string;
    };
    AutoChannelSettings: {
      disconnectWhenEmpty: boolean;
      enabled: boolean;
      idleTimeoutSeconds: number;
      ignoredChannels: string[];
      ignoredUids: string[];
      joinDelaySeconds: number;
      pollIntervalSeconds: number;
      resumePlaybackOnReconnect: boolean;
      selectionStrategy: components["schemas"]["SelectionStrategy"];
    };
    AutoChannelState: "DISABLED" | "CONNECTED" | "WAITING_IDLE_TIMEOUT" | "MOVING_CHANNEL" | "DISCONNECTING" | "WAITING_FOR_USERS" | "WAITING_JOIN_DELAY" | "CONNECTING" | "MANUALLY_DISCONNECTED" | "ERROR";
    AutoChannelStatusSnapshot: {
      channelChangeAt?: string | null;
      channelId?: string | null;
      channelName?: string | null;
      channelUsers: number;
      disconnectAt?: string | null;
      enabled: boolean;
      lastReason?: string | null;
      nextTarget?: string | null;
      reconnectAt?: string | null;
      serverUsers: number;
      state: components["schemas"]["AutoChannelState"];
    };
    BotAvatarResponse: {
      bytes: number;
      custom: boolean;
      md5: string;
      mode?: string | null;
      synced: boolean;
      warning?: string | null;
    };
    BotStatus: {
      channelId?: string | null;
      connected: boolean;
      error?: string | null;
    };
    BotStatusResponse: components["schemas"]["BotStatus"] & {
      uptimeSeconds: number;
    };
    BrowserIceServer: {
      credential?: string | null;
      urls: string[];
      username?: string | null;
    };
    BrowserVideoAnswerRequest: {
      sdp: string;
      viewerId: string;
    };
    BrowserVideoIceRequest: {
      candidate: string;
      sdpMid?: string | null;
      sdpMlineIndex?: number | null;
      viewerId: string;
    };
    BrowserVideoOfferResponse: {
      iceServers?: components["schemas"]["BrowserIceServer"][];
      sdp: string;
      sessionId: string;
      viewerId: string;
    };
    CancelVoiceModelRequest: {
      id: string;
      provider: string;
    };
    CloudflareDnsRecord: {
      content: string;
      name: string;
      priority?: number | null;
      proxiable?: boolean | null;
      proxied?: boolean | null;
      ttl: number;
      type: string;
    };
    CloudflareDnsResponse: {
      records: components["schemas"]["CloudflareDnsRecord"][];
      zone: components["schemas"]["CloudflareZone"];
    };
    CloudflareZone: {
      id: string;
      name: string;
      status: string;
    };
    Command: {
      cooldown_seconds: number;
      created_at: string;
      description: string;
      enabled: number;
      id: number;
      name: string;
      permission: string;
      sound_id: number;
      trigger: string;
      updated_at: string;
    };
    ContainerAction: "start" | "stop" | "restart";
    ContainerControlResponse: {
      action: components["schemas"]["ContainerAction"];
      container: string;
      message: string;
      ok: boolean;
      requestId: string;
    };
    ContainerEntry: {
      allowed: boolean;
      name: string;
      protected: boolean;
      state: string;
      status: string;
    };
    ContainerLogsResponse: {
      container: string;
      logs: string;
      tail: number;
      truncated: boolean;
    };
    CreateCommandRequest: {
      cooldown_seconds?: number;
      description?: string;
      enabled?: boolean;
      name: string;
      permission?: string;
      sound_id: number;
      trigger?: string | null;
    };
    CreateEventRequest: {
      channel_id?: string | null;
      enabled?: boolean;
      event_type: string;
      sound_id: number;
      target_uid?: string | null;
    };
    CreatePlaylistRequest: {
      name: string;
    };
    DatabaseMetricsSnapshot: {
      dbOperationsTotal: number;
      mutexContentionsTotal: number;
      mutexHoldMsTotal: number;
      mutexWaitMsTotal: number;
      readOperationsTotal: number;
      readerPoolSize: number;
      writeOperationsTotal: number;
    };
    DiscordGuildInfo: {
      id: string;
      name: string;
      voiceChannels: components["schemas"]["DiscordVoiceChannelInfo"][];
    };
    DiscordJoinBody: {
      channelId: string;
      guildId: string;
    };
    DiscordStatus: {
      activeChannelId?: string | null;
      activeChannelName?: string | null;
      activeGuildId?: string | null;
      botUsername?: string | null;
      connected: boolean;
      enabled: boolean;
      guilds: components["schemas"]["DiscordGuildInfo"][];
      lastError?: string | null;
    };
    DiscordVoiceChannelInfo: {
      id: string;
      name: string;
      userCount: number;
    };
    DiskEntry: {
      availableKib: number;
      filesystem: string;
      mount: string;
      percent: string;
      totalKib: number;
      usedKib: number;
    };
    DnsSyncOutcome: {
      description: string;
      httpStatus?: number | null;
      ipv6?: string | null;
      kind: components["schemas"]["DnsSyncResultKind"];
      requestId: string;
      updated?: boolean | null;
    };
    DnsSyncResultKind: "success" | "error" | "pending" | "unknown";
    ErrorBody: {
      diagnostic?: components["schemas"]["VoiceError"] | null;
      error: string;
    };
    EventTrigger: {
      channel_id?: string | null;
      created_at: string;
      enabled: number;
      event_type: string;
      id: number;
      sound_id: number;
      target_uid?: string | null;
      updated_at: string;
    };
    HealthResponse: {
      ok: boolean;
    };
    HistoryEntry: {
      action: string;
      artist?: string | null;
      category: string;
      channel_id?: string | null;
      command_name?: string | null;
      completed_at?: string | null;
      correlation_id?: string | null;
      created_at: string;
      error_message?: string | null;
      id: string;
      kind: string;
      metadata: unknown;
      played_at: string;
      provider?: string | null;
      queue_item_id?: string | null;
      requested_by: string;
      requested_name?: string | null;
      resource_id?: string | null;
      source: string;
      started_at?: string | null;
      status: string;
      target_adapter: string;
      title: string;
      updated_at: string;
    };
    HostAdminAuditEntry: {
      action: string;
      actor: string;
      createdAt: string;
      detail?: string | null;
      guildId?: string | null;
      id: number;
      outcome: string;
      requestId: string;
      source: string;
      target?: string | null;
    };
    HostAdminOverview: {
      allowedContainers: string[];
      cloudflareConfigured: boolean;
      dockerAvailable: boolean;
      enabled: boolean;
      n8nConfigured: boolean;
      runningInDocker: boolean;
      teamspeakPanel: components["schemas"]["TeamSpeakPanelStatus"];
    };
    HostContainersResponse: {
      available: boolean;
      entries: components["schemas"]["ContainerEntry"][];
      running: number;
      summary: string;
      total: number;
    };
    HostDiskResponse: {
      entries: components["schemas"]["DiskEntry"][];
      scope: components["schemas"]["MetricScope"];
    };
    HostNetworkResponse: {
      addresses: components["schemas"]["NetworkAddressEntry"][];
      gateway: string;
      hostname: string;
      scope: components["schemas"]["MetricScope"];
    };
    HostStatusResponse: {
      containersRunning: number;
      containersSummary: string;
      containersTotal: number;
      cpuDisplay: string;
      cpuPercent?: number | null;
      dockerAvailable: boolean;
      memoryDisplay: string;
      memoryTotalBytes: number;
      memoryUsedBytes: number;
      scope: components["schemas"]["MetricScope"];
      temperatureCelsius?: number | null;
      temperatureDisplay: string;
      uptimeDisplay: string;
      uptimeSeconds: number;
    };
    ImportKwsModelRequest: {
      dataBase64: string;
      filename: string;
      wakeWord?: string | null;
    };
    InstallExternalVoiceModelRequest: {
      configUrl?: string | null;
      modelId?: string | null;
      provider?: string;
      url: string;
    };
    InstallVoiceModelRequest: {
      modelId: string;
    };
    JoinChannelRequest: {
      channelId: string;
    };
    LoginRequest: {
      password: string;
      username: string;
    };
    ManagedModelRecord: {
      manifest: components["schemas"]["ModelManifest"];
      status: components["schemas"]["ModelLifecycleStatus"];
      validationError?: string | null;
    };
    MatchedTriggerSummary: {
      action: string;
      id: string;
      name: string;
    };
    MediaTarget: "teamspeak" | "discord" | "web";
    MetricScope: "host" | "container" | "unknown";
    ModelLifecycleStatus: "not_installed" | "downloading" | "validating" | "installed" | "active" | "failed";
    ModelManifest: {
      architecture: string;
      category: components["schemas"]["ProviderCategory"];
      commercialRestrictions?: string | null;
      description: string;
      diskBytes: number;
      estimatedRamMb?: number | null;
      format: string;
      id: string;
      languages: string[];
      license: string;
      name: string;
      optionalFiles: string[];
      provider: string;
      quantization?: string | null;
      requiredFiles: string[];
      sampleRateHz?: number | null;
      schemaVersion: number;
      sha256?: string | null;
      supportedArches: string[];
      version: string;
    };
    ModelStorageSummary: {
      activeCount: number;
      byCategoryBytes: Record<string, number>;
      installedCount: number;
      totalBytes: number;
    };
    MusicHistoryRow: {
      artist?: string | null;
      error_message?: string | null;
      id: string;
      played_at: string;
      requested_by: string;
      status: string;
      title: string;
      track_id: number;
    };
    MusicPlaylist: {
      created_at: string;
      id: number;
      name: string;
    };
    MusicPlaylistDetail: {
      playlist: components["schemas"]["MusicPlaylist"];
      tracks: components["schemas"]["MusicTrack"][];
    };
    MusicSearchResult: {
      album?: string | null;
      artist?: string | null;
      durationMs?: number | null;
      playable: boolean;
      provider: string;
      providerId: string;
      thumbnail?: string | null;
      title: string;
      url: string;
    };
    MusicTrack: {
      album?: string | null;
      artist?: string | null;
      created_at: string;
      duration_ms?: number | null;
      id: number;
      playable: number;
      provider: string;
      provider_id: string;
      thumbnail?: string | null;
      title: string;
      url: string;
    };
    MusicUrlRequest: {
      target?: components["schemas"]["MediaTarget"] | null;
      url: string;
    };
    NetworkAddressEntry: {
      address: string;
      family: string;
      name: string;
    };
    NowPlayingMediaType: "music" | "sound" | "video";
    NowPlayingSnapshot: {
      active: boolean;
      album?: string | null;
      artist?: string | null;
      durationMs?: number | null;
      error?: string | null;
      hasVideo: boolean;
      listeners: number;
      mediaType?: components["schemas"]["NowPlayingMediaType"] | null;
      positionMs?: number | null;
      requestedBy?: string | null;
      sessionId?: string | null;
      source?: string | null;
      startedAt?: string | null;
      state: components["schemas"]["NowPlayingState"];
      target?: components["schemas"]["MediaTarget"] | null;
      title?: string | null;
      transport?: components["schemas"]["NowPlayingTransport"] | null;
      updatedAt: string;
    };
    NowPlayingState: "idle" | "connecting" | "buffering" | "playing" | "paused" | "error";
    NowPlayingTransport: {
      audioCodec: string;
      channels: number;
      kind: "http_ogg_opus";
      mimeType: string;
      sampleRateHz: number;
      streamUrl: string;
    } | {
      answerUrl: string;
      audioCodec: string;
      disconnectUrlTemplate: string;
      iceUrl: string;
      kind: "web_rtc";
      offerUrl: string;
      videoCodec: string;
    } | {
      audioCodec: string;
      kind: "http_webm";
      mimeType: string;
      streamUrl: string;
      videoCodec: string;
    };
    NowPlayingVideoDiagnosticsResponse: {
      active: boolean;
      audioCodec?: string | null;
      bitrateKbps?: number | null;
      fps?: number | null;
      resolution?: string | null;
      sessionId?: string | null;
      state: string;
      target?: components["schemas"]["MediaTarget"] | null;
      transport?: string | null;
      videoCodec?: string | null;
      viewers: number;
      webm?: components["schemas"]["WebmStreamMetrics"] | null;
    };
    OkResponse: {
      ok: boolean;
    };
    OverviewCounts: {
      channels: number;
      commands: number;
      sounds: number;
      users: number;
    };
    OverviewResponse: {
      autoChannel: components["schemas"]["AutoChannelStatusSnapshot"];
      bot: components["schemas"]["BotStatus"];
      counts: components["schemas"]["OverviewCounts"];
      generatedAt: string;
      playback: components["schemas"]["PlaybackStatus"];
      recentHistory: components["schemas"]["HistoryEntry"][];
      video: components["schemas"]["VideoPlaybackStatus"];
    };
    PaginatedResponse_HistoryEntry: {
      data: ({
        action: string;
        artist?: string | null;
        category: string;
        channel_id?: string | null;
        command_name?: string | null;
        completed_at?: string | null;
        correlation_id?: string | null;
        created_at: string;
        error_message?: string | null;
        id: string;
        kind: string;
        metadata: unknown;
        played_at: string;
        provider?: string | null;
        queue_item_id?: string | null;
        requested_by: string;
        requested_name?: string | null;
        resource_id?: string | null;
        source: string;
        started_at?: string | null;
        status: string;
        target_adapter: string;
        title: string;
        updated_at: string;
      })[];
      meta: components["schemas"]["PaginationMeta"];
    };
    PaginatedResponse_TorrentFileEntry: {
      data: {
        index: number;
        name: string;
        path: string;
        sizeBytes: number;
      }[];
      meta: components["schemas"]["PaginationMeta"];
    };
    PaginatedResponse_Value: {
      data: unknown[];
      meta: components["schemas"]["PaginationMeta"];
    };
    PaginatedResponse_VideoHistoryItem: {
      data: ({
        error?: string | null;
        id: string;
        playedAt: string;
        requestedBy: string;
        status: string;
        targetAdapter: string;
        video: unknown;
      })[];
      meta: components["schemas"]["PaginationMeta"];
    };
    PaginatedResponse_VideoItem: {
      data: ({
        createdAt: string;
        description: string;
        duration: number;
        fps: number;
        height: number;
        id: string;
        mimeType: string;
        provider: string;
        sizeBytes: number;
        sourceUrl?: string | null;
        thumbnailUrl: string;
        title: string;
        width: number;
      })[];
      meta: components["schemas"]["PaginationMeta"];
    };
    PaginatedResponse_VoiceHistoryEntry: {
      data: ({
        action?: string | null;
        confidence: number;
        error?: string | null;
        executedAt: string;
        id: string;
        latencyMs: number;
        phraseMatched: string;
        spokenText?: string | null;
        status: components["schemas"]["VoiceHistoryStatus"];
        triggerId?: string | null;
        triggerName: string;
      })[];
      meta: components["schemas"]["PaginationMeta"];
    };
    PaginationMeta: {
      hasNextPage: boolean;
      hasPreviousPage: boolean;
      limit: number;
      page: number;
      total: number;
      totalPages: number;
    };
    PausedResponse: {
      paused: boolean;
    };
    PlaySoundRequest: {
      soundId: number;
      target?: components["schemas"]["MediaTarget"] | null;
    };
    PlayVideoRequest: {
      description?: string | null;
      fileIndex?: number | null;
      provider?: string;
      resolutionId?: string | null;
      sourceUrl?: string | null;
      target?: string | null;
      title?: string | null;
      videoId?: string | null;
    };
    PlaybackItem: {
      commandId?: number | null;
      id: string;
      musicId?: number | null;
      requestedBy: string;
      requestedName?: string | null;
      soundId: number;
      source: string;
      targetAdapter?: components["schemas"]["MediaTarget"];
      title?: string | null;
    };
    PlaybackStatus: {
      current?: components["schemas"]["PlaybackItem"] | null;
      musicVolume: number;
      musicVolumes: components["schemas"]["AdapterVolumeMap"];
      paused: boolean;
      progressMs: number;
      repeat: components["schemas"]["RepeatMode"];
      soundVolumes: components["schemas"]["AdapterVolumeMap"];
      volume: number;
    };
    PreviewTtsTemplateRequest: {
      action: string;
      speak?: boolean;
      template: string;
    };
    PreviewTtsTemplateResponse: {
      diagnostic?: components["schemas"]["VoiceError"] | null;
      fallbackProvider?: string | null;
      message: string;
      renderedText: string;
      spoken: boolean;
    };
    ProviderCapabilities: {
      commercialOptIn: boolean;
      languages: string[];
      offline: boolean;
      sampleRatesHz: number[];
      streaming: boolean;
      supportsCustomModels: boolean;
    };
    ProviderCategory: "vad" | "kws" | "stt" | "tts";
    ProviderHealth: {
      capabilities: components["schemas"]["ProviderCapabilities"];
      category: components["schemas"]["ProviderCategory"];
      detail?: string | null;
      displayName: string;
      lastError?: string | null;
      latencyMs?: number | null;
      providerId: string;
      state: components["schemas"]["ProviderLifecycleState"];
    };
    ProviderLifecycleState: "registered" | "configured" | "initialized" | "operational" | "unavailable" | "recovering" | "failed";
    ReadyResponse: {
      database: boolean;
      ok: boolean;
    };
    ReorderQueueRequest: {
      ids: string[];
      target?: components["schemas"]["MediaTarget"] | null;
    };
    RepeatMode: "off" | "one" | "all";
    RepeatResponse: {
      repeat: components["schemas"]["RepeatMode"];
    };
    ResolvedActionContext: {
      artistName?: string | null;
      channelId?: string | null;
      channelName?: string | null;
      provider?: string | null;
      query?: string | null;
      soundId?: number | null;
      soundName?: string | null;
      text?: string | null;
      trackTitle?: string | null;
      username?: string | null;
      videoId?: string | null;
      videoName?: string | null;
      volume?: number | null;
    };
    SeekRequest: {
      positionMs: number;
    };
    SelectionStrategy: "most_users" | "first_available";
    SessionCloseReason: "completed" | "no_command_matched" | "timeout" | "cancelled" | "disconnected" | {
      error: string;
    };
    SettingsPatchRequest: {
      botName?: string | null;
      channel?: string | null;
      host?: string | null;
      maxDurationSeconds?: number | null;
      maxUploadMb?: number | null;
      musicEnabled?: boolean | null;
      musicVolume?: number | null;
      port?: number | null;
      prefix?: string | null;
      spotifyEnabled?: boolean | null;
      spotifyMarket?: string | null;
      torrentEnabled?: boolean | null;
      ttsEnabled?: boolean | null;
      ttsLanguage?: string | null;
      ttsProvider?: string | null;
      videoEnabled?: boolean | null;
      videoLocalEnabled?: boolean | null;
      videoMaxStorageSizeGb?: number | null;
      videoYoutubeEnabled?: boolean | null;
      volume?: number | null;
      youtubeEnabled?: boolean | null;
      youtubeMusicEnabled?: boolean | null;
    };
    SettingsSnapshot: components["schemas"]["ApplicationSettings"] & {
      host: string;
      maxDurationSeconds: number;
      maxUploadMb: number;
      port: number;
    };
    SimulateVoiceRequest: {
      dryRun?: boolean;
      text: string;
    };
    Sound: {
      created_at: string;
      duration_ms?: number | null;
      file_path: string;
      id: number;
      mime_type: string;
      name: string;
      original_filename: string;
      size_bytes: number;
      stored_filename: string;
      updated_at: string;
      volume: number;
    };
    StandaloneKwsTestRequest: {
      activationPolicy?: string | null;
      audioBase64: string;
      provider?: string | null;
      sensitivity?: number | null;
      wakeWord?: string | null;
    };
    StandaloneKwsTestResponse: {
      detected: boolean;
      durationMs: number;
      latencyMs: number;
      providerId: string;
      score?: number | null;
      trailingCommandText?: string | null;
      wakeWord: string;
    };
    StandaloneSttRequest: {
      audioBase64: string;
      language?: string | null;
      model?: string | null;
      provider?: string | null;
    };
    StandaloneSttResponse: {
      confidence?: number | null;
      durationMs: number;
      inputSampleRateHz: number;
      latencyMs: number;
      model: string;
      provider: string;
      text: string;
    };
    StandaloneTtsRequest: {
      model?: string | null;
      provider?: string | null;
      speed?: number | null;
      text: string;
      voice?: string | null;
    };
    StandaloneTtsResponse: {
      audioBase64: string;
      diagnostic?: components["schemas"]["VoiceError"] | null;
      fallbackUsed: boolean;
      latencyMs: number;
      mimeType: string;
      provider: string;
    };
    SwitchVoiceModelRequest: {
      category: components["schemas"]["ProviderCategory"];
      modelId: string;
    };
    TeamSpeakPanelStatus: {
      channelCount: number;
      channelId?: string | null;
      configured: boolean;
      connected: boolean;
      enabled: boolean;
      lastError?: string | null;
      messageId?: string | null;
      onlineUsers: number;
    };
    TorrentFileEntry: {
      index: number;
      name: string;
      path: string;
      sizeBytes: number;
    };
    TorrentPlaybackMetrics: {
      bufferBytes: number;
      bufferSeconds?: number | null;
      cacheBytes: number;
      downloadBytesPerSecond: number;
      peers: number;
      receivedBytes: number;
      swarm: string;
      temporaryBytes: number;
    };
    TorrentResolutionResponse: {
      declaredSizeBytes?: number | null;
      files: components["schemas"]["PaginatedResponse_TorrentFileEntry"];
      infoHash: string;
      metadataStatus: string;
      resolutionId: string;
      title: string;
    };
    TorrentResolveRequest: {
      magnet: string;
    };
    TrackIdRequest: {
      trackId: number;
    };
    TsChannel: {
      id: string;
      name: string;
      parentId: string;
    };
    TsUser: {
      channelId: string;
      id: number;
      name: string;
      uid: string;
    };
    UpdateCommandRequest: {
      cooldown_seconds?: number | null;
      description?: string | null;
      enabled?: boolean | null;
      name?: string | null;
      permission?: string | null;
      sound_id?: number | null;
      trigger?: string | null;
    };
    UpdateEventRequest: {
      channel_id?: string | null;
      enabled?: boolean | null;
      event_type?: string | null;
      sound_id?: number | null;
      target_uid?: string | null;
    };
    UpdateSoundRequest: {
      name?: string | null;
      target?: components["schemas"]["MediaTarget"] | null;
      volume?: number | null;
    };
    UpdateVideoRequest: {
      description?: string | null;
      title?: string | null;
    };
    UpdateVoiceProviderConfigRequest: {
      apiKey?: string | null;
      clearApiKey?: boolean;
      enabled: boolean;
      endpointUrl?: string;
      region?: string | null;
      timeoutMs?: number;
      voiceId?: string | null;
    };
    UpdateVoiceTriggerBody: components["schemas"]["VoiceTriggerInput"] | {
      enabled: boolean;
    };
    UploadSoundBody: {
      file: string;
      name?: string | null;
      trim_end_ms?: number | null;
      trim_start_ms?: number | null;
      volume?: number | null;
    };
    VideoAdapterVolumeMap: {
      discord: number;
      teamspeak: number;
      web: number;
    };
    VideoHistoryItem: {
      error?: string | null;
      id: string;
      playedAt: string;
      requestedBy: string;
      status: string;
      targetAdapter: string;
      video: unknown;
    };
    VideoItem: {
      createdAt: string;
      description: string;
      duration: number;
      fps: number;
      height: number;
      id: string;
      mimeType: string;
      provider: string;
      sizeBytes: number;
      sourceUrl?: string | null;
      thumbnailUrl: string;
      title: string;
      width: number;
    };
    VideoPlaybackStatus: {
      available: boolean;
      bitrateKbps: number;
      currentVideo?: components["schemas"]["VideoItem"] | null;
      duration?: number | null;
      fps: number;
      position: number;
      repeat: components["schemas"]["RepeatMode"];
      resolution: string;
      seekable: boolean;
      state: components["schemas"]["VideoPlayerState"];
      target?: components["schemas"]["MediaTarget"] | null;
      torrent?: components["schemas"]["TorrentPlaybackMetrics"] | null;
      viewers: number;
      volume: number;
      volumesByTarget: components["schemas"]["VideoAdapterVolumeMap"];
    };
    VideoPlayerState: "IDLE" | "CONNECTING" | "BUFFERING" | "PLAYING" | "PAUSED" | "STOPPED" | "ERROR";
    VideoReorderRequest: {
      ids: string[];
      target?: string | null;
    };
    VideoRepeatRequest: {
      repeat?: components["schemas"]["RepeatMode"] | null;
    };
    VideoSeekRequest: {
      position: number;
    };
    VideoVolumeRequest: {
      target?: string | null;
      volume: number;
    };
    VoiceActionParameters: {
      channelId?: string | null;
      query?: string | null;
      soundId?: number | null;
      text?: string | null;
      videoId?: string | null;
      volume?: number | null;
    };
    VoiceDiagnostic: {
      category: string;
      code: string;
      correlationId: string;
      httpStatus?: number | null;
      model?: string | null;
      possibleCause: string;
      providerCode?: string | null;
      recommendedAction: string;
      recoverable: boolean;
      responseBody?: string | null;
      technicalDetails: string;
      voice?: string | null;
    };
    VoiceError: components["schemas"]["VoiceDiagnostic"] & {
      kind: components["schemas"]["VoiceErrorKind"];
      message: string;
      provider: string;
    };
    VoiceErrorKind: "recoverable" | "fatal";
    VoiceHistoryEntry: {
      action?: string | null;
      confidence: number;
      error?: string | null;
      executedAt: string;
      id: string;
      latencyMs: number;
      phraseMatched: string;
      spokenText?: string | null;
      status: components["schemas"]["VoiceHistoryStatus"];
      triggerId?: string | null;
      triggerName: string;
    };
    VoiceHistoryStatus: "simulated" | "completed" | "error" | "ignored";
    VoiceMatchType: "exact" | "contains" | "pattern";
    VoiceModelDownloadProgress: {
      diagnostic?: components["schemas"]["VoiceError"] | null;
      downloadedBytes: number;
      error?: string | null;
      id: string;
      kind: string;
      name: string;
      percent: number;
      provider: string;
      stage: string;
      status: string;
      totalBytes?: number | null;
    };
    VoiceModelInfo: {
      active?: boolean;
      description: string;
      download?: components["schemas"]["VoiceModelDownloadProgress"] | null;
      id: string;
      installed: boolean;
      kind: string;
      language: string;
      loaded?: boolean;
      name: string;
      provider: string;
      removable: boolean;
      sizeLabel: string;
      validationError?: string | null;
    };
    VoiceProvider: {
      available: boolean;
      error?: string | null;
      id: string;
      kind: string;
      latencyMs?: number | null;
      name: string;
    };
    VoiceProviderConfigResponse: {
      category: string;
      enabled: boolean;
      endpointUrl: string;
      hasApiKey: boolean;
      providerId: string;
      region?: string | null;
      timeoutMs: number;
      updatedAt?: string | null;
      voiceId?: string | null;
    };
    VoiceProviderDiagnosticHealth: components["schemas"]["ProviderHealth"] & {
      diagnostic?: components["schemas"]["VoiceError"] | null;
    };
    VoiceRecognitionMode: "restricted" | "free";
    VoiceRecognitionStatus: {
      detail: string;
      lastRecognizedAt?: string | null;
      state: string;
    };
    VoiceSessionSnapshot: {
      closeReason?: components["schemas"]["SessionCloseReason"] | null;
      correlationId: string;
      executedCommands: number;
      selectedSttProvider: string;
      sessionId: string;
      source: components["schemas"]["AudioSource"];
      state: components["schemas"]["VoiceSessionState"];
    };
    VoiceSessionState: "idle" | "wake_detected" | "acknowledging" | "listening_command" | "transcribing" | "executing" | "cooldown";
    VoiceSettings: {
      activationPolicy?: string;
      enabled: boolean;
      language: string;
      maxConcurrentSessions?: number;
      recognitionMode?: components["schemas"]["VoiceRecognitionMode"];
      sttModel: string;
      sttProvider: string;
      ttsEnabled: boolean;
      ttsFallbackEnabled?: boolean;
      ttsModel: string;
      ttsProvider: string;
      ttsSpeed: number;
      ttsVoice: string;
      ttsVolume: number;
      unrecognizedResponseTts?: string;
      vadProvider?: string;
      wakeWord: string;
      wakeWordModel?: string;
      wakeWordProvider?: string;
      wakeWordSensitivity: number;
      wakeWordTimeoutSeconds: number;
      whisperThreads?: number;
    };
    VoiceSimulationResult: {
      confidence: number;
      matchedTrigger?: components["schemas"]["MatchedTriggerSummary"] | null;
      message: string;
      parameters: components["schemas"]["VoiceActionParameters"];
      phraseMatched?: string | null;
      recognized: boolean;
      responseTts?: string | null;
    };
    VoiceTrigger: {
      action: string;
      cooldownSeconds: number;
      createdAt: string;
      description: string;
      enabled: boolean;
      id: string;
      matchType: components["schemas"]["VoiceMatchType"];
      minConfidence: number;
      name: string;
      parameters: components["schemas"]["VoiceActionParameters"];
      permissions: string[];
      phrases: string[];
      priority: number;
      requireWakeWord: boolean;
      responseTts: string;
      updatedAt: string;
    };
    VoiceTriggerInput: {
      action: string;
      cooldownSeconds?: number;
      description?: string;
      enabled?: boolean;
      matchType: components["schemas"]["VoiceMatchType"];
      minConfidence?: number;
      name: string;
      parameters?: components["schemas"]["VoiceActionParameters"];
      permissions?: string[];
      phrases: string[];
      priority?: number;
      requireWakeWord?: boolean;
      responseTts?: string;
    };
    VolumeRequest: {
      target?: components["schemas"]["MediaTarget"] | null;
      volume: number;
    };
    VolumeResponse: {
      target: components["schemas"]["MediaTarget"];
      volume: number;
    };
    WebContainerControlBody: {
      action: components["schemas"]["ContainerAction"];
      confirmed: boolean;
    };
    WebDnsSyncBody: {
      confirmed: boolean;
    };
    WebmStreamMetrics: {
      audioFrames: number;
      avSkewMs?: number | null;
      bytesMuxed: number;
      lastAudioMs?: number | null;
      lastVideoMs?: number | null;
      videoFrames: number;
      videoKeyframes: number;
      viewers: number;
    };
  };
}

export interface paths {
  "/api/activity/config": {
      get: {
        responses: {
          "200": components["schemas"]["ActivityConfigResponse"];
        };
      };
  };
  "/api/activity/refresh": {
      post: {
        responses: {
          "200": components["schemas"]["ActivityTokenRefreshResponse"];
          "401": components["schemas"]["ErrorBody"];
          "403": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/activity/revoke": {
      post: {
        responses: {
          "200": components["schemas"]["OkResponse"];
          "401": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/activity/session": {
      get: {
        responses: {
          "200": components["schemas"]["ActivitySessionResponse"];
          "401": components["schemas"]["ErrorBody"];
          "403": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/activity/stream": {
      get: {
        responses: {
          "200": unknown;
          "401": components["schemas"]["ErrorBody"];
          "403": components["schemas"]["ErrorBody"];
          "404": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/activity/token": {
      post: {
        requestBody: components["schemas"]["ActivityTokenExchangeRequest"];
        responses: {
          "200": components["schemas"]["ActivityTokenExchangeResponse"];
          "400": components["schemas"]["ErrorBody"];
          "403": components["schemas"]["ErrorBody"];
          "503": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/auth/login": {
      post: {
        requestBody: components["schemas"]["LoginRequest"];
        responses: {
          "200": components["schemas"]["AuthUserResponse"];
          "401": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/auth/logout": {
      post: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/auth/me": {
      get: {
        responses: {
          "200": components["schemas"]["AuthUserResponse"];
          "401": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/auto-channel/settings": {
      get: {
        responses: {
          "200": components["schemas"]["AutoChannelSettings"];
        };
      };
      patch: {
        requestBody: components["schemas"]["AutoChannelSettings"];
        responses: {
          "200": components["schemas"]["AutoChannelSettings"];
          "400": components["schemas"]["ErrorBody"];
          "403": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/auto-channel/status": {
      get: {
        responses: {
          "200": components["schemas"]["AutoChannelStatusSnapshot"];
        };
      };
  };
  "/api/bot/avatar": {
      get: {
        responses: {
          "200": unknown;
        };
      };
      post: {
        responses: {
          "200": components["schemas"]["BotAvatarResponse"];
        };
      };
      delete: {
        responses: {
          "200": components["schemas"]["BotAvatarResponse"];
        };
      };
  };
  "/api/bot/connect": {
      post: {
        responses: {
          "200": components["schemas"]["BotStatus"];
        };
      };
  };
  "/api/bot/disconnect": {
      post: {
        responses: {
          "200": components["schemas"]["BotStatus"];
        };
      };
  };
  "/api/bot/join": {
      post: {
        requestBody: components["schemas"]["JoinChannelRequest"];
        responses: {
          "200": components["schemas"]["BotStatus"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/bot/leave": {
      post: {
        responses: {
          "200": components["schemas"]["BotStatus"];
          "409": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/bot/reconnect": {
      post: {
        responses: {
          "200": components["schemas"]["BotStatus"];
        };
      };
  };
  "/api/bot/status": {
      get: {
        responses: {
          "200": components["schemas"]["BotStatusResponse"];
        };
      };
  };
  "/api/commands": {
      get: {
        responses: {
          "200": components["schemas"]["Command"][];
        };
      };
      post: {
        requestBody: components["schemas"]["CreateCommandRequest"];
        responses: {
          "200": components["schemas"]["Command"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/commands/{id}": {
      get: {
        responses: {
          "200": components["schemas"]["Command"] | null;
        };
      };
      patch: {
        requestBody: components["schemas"]["UpdateCommandRequest"];
        responses: {
          "200": components["schemas"]["Command"];
          "404": components["schemas"]["ErrorBody"];
        };
      };
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/commands/{id}/execute": {
      post: {
        responses: {
          "200": components["schemas"]["PlaybackItem"];
          "404": components["schemas"]["ErrorBody"];
          "429": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/diagnostics": {
      get: {
        responses: {
          "200": unknown;
        };
      };
  };
  "/api/diagnostics/export": {
      get: {
        responses: {
          "200": unknown;
        };
      };
  };
  "/api/diagnostics/history": {
      get: {
        responses: {
          "200": unknown;
        };
      };
  };
  "/api/diagnostics/logs": {
      get: {
        responses: {
          "200": unknown;
        };
      };
  };
  "/api/diagnostics/metrics": {
      get: {
        responses: {
          "200": unknown;
        };
      };
  };
  "/api/diagnostics/otel": {
      get: {
        responses: {
          "200": unknown;
        };
      };
  };
  "/api/discord/join": {
      post: {
        requestBody: components["schemas"]["DiscordJoinBody"];
        responses: {
          "200": components["schemas"]["DiscordStatus"];
        };
      };
  };
  "/api/discord/leave": {
      post: {
        responses: {
          "200": components["schemas"]["DiscordStatus"];
        };
      };
  };
  "/api/discord/status": {
      get: {
        responses: {
          "200": components["schemas"]["DiscordStatus"];
        };
      };
  };
  "/api/events": {
      get: {
        responses: {
          "200": components["schemas"]["EventTrigger"][];
        };
      };
      post: {
        requestBody: components["schemas"]["CreateEventRequest"];
        responses: {
          "200": components["schemas"]["EventTrigger"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/events/{id}": {
      patch: {
        requestBody: components["schemas"]["UpdateEventRequest"];
        responses: {
          "200": components["schemas"]["EventTrigger"];
          "404": components["schemas"]["ErrorBody"];
        };
      };
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/health": {
      get: {
        responses: {
          "200": components["schemas"]["HealthResponse"];
        };
      };
  };
  "/api/history": {
      get: {
        responses: {
          "200": components["schemas"]["PaginatedResponse_HistoryEntry"];
        };
      };
  };
  "/api/host-admin/audit": {
      get: {
        responses: {
          "200": components["schemas"]["HostAdminAuditEntry"][];
        };
      };
  };
  "/api/host-admin/containers": {
      get: {
        responses: {
          "200": components["schemas"]["HostContainersResponse"];
        };
      };
  };
  "/api/host-admin/containers/{name}/control": {
      post: {
        requestBody: components["schemas"]["WebContainerControlBody"];
        responses: {
          "200": components["schemas"]["ContainerControlResponse"];
        };
      };
  };
  "/api/host-admin/containers/{name}/logs": {
      get: {
        responses: {
          "200": components["schemas"]["ContainerLogsResponse"];
        };
      };
  };
  "/api/host-admin/disk": {
      get: {
        responses: {
          "200": components["schemas"]["HostDiskResponse"];
        };
      };
  };
  "/api/host-admin/dns": {
      get: {
        responses: {
          "200": components["schemas"]["CloudflareDnsResponse"];
        };
      };
  };
  "/api/host-admin/dns/sync": {
      post: {
        requestBody: components["schemas"]["WebDnsSyncBody"];
        responses: {
          "200": components["schemas"]["DnsSyncOutcome"];
        };
      };
  };
  "/api/host-admin/network": {
      get: {
        responses: {
          "200": components["schemas"]["HostNetworkResponse"];
        };
      };
  };
  "/api/host-admin/overview": {
      get: {
        responses: {
          "200": components["schemas"]["HostAdminOverview"];
        };
      };
  };
  "/api/host-admin/status": {
      get: {
        responses: {
          "200": components["schemas"]["HostStatusResponse"];
        };
      };
  };
  "/api/music/favorites": {
      get: {
        responses: {
          "200": components["schemas"]["MusicTrack"][];
        };
      };
      post: {
        requestBody: components["schemas"]["TrackIdRequest"];
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/music/favorites/{id}": {
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/music/history": {
      get: {
        responses: {
          "200": components["schemas"]["MusicHistoryRow"][];
        };
      };
  };
  "/api/music/playlists": {
      get: {
        responses: {
          "200": components["schemas"]["MusicPlaylist"][];
        };
      };
      post: {
        requestBody: components["schemas"]["CreatePlaylistRequest"];
        responses: {
          "200": components["schemas"]["MusicPlaylist"];
        };
      };
  };
  "/api/music/playlists/{id}": {
      get: {
        responses: {
          "200": components["schemas"]["MusicPlaylistDetail"];
        };
      };
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/music/playlists/{id}/tracks": {
      post: {
        requestBody: components["schemas"]["TrackIdRequest"];
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/music/queue": {
      post: {
        requestBody: components["schemas"]["MusicUrlRequest"];
        responses: {
          "200": components["schemas"]["PlaybackItem"];
        };
      };
  };
  "/api/music/resolve": {
      post: {
        requestBody: components["schemas"]["MusicUrlRequest"];
        responses: {
          "200": components["schemas"]["MusicTrack"];
        };
      };
  };
  "/api/music/search": {
      get: {
        responses: {
          "200": components["schemas"]["MusicSearchResult"][];
        };
      };
  };
  "/api/music/volume": {
      post: {
        requestBody: components["schemas"]["VolumeRequest"];
        responses: {
          "200": components["schemas"]["VolumeResponse"];
        };
      };
  };
  "/api/now-playing/stream": {
      get: {
        responses: {
          "200": unknown;
          "409": components["schemas"]["ErrorBody"];
          "503": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/now-playing/video/answer": {
      post: {
        requestBody: components["schemas"]["BrowserVideoAnswerRequest"];
        responses: {
          "200": components["schemas"]["OkResponse"];
          "400": components["schemas"]["ErrorBody"];
          "409": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/now-playing/video/diagnostics": {
      get: {
        responses: {
          "200": components["schemas"]["NowPlayingVideoDiagnosticsResponse"];
        };
      };
  };
  "/api/now-playing/video/ice": {
      post: {
        requestBody: components["schemas"]["BrowserVideoIceRequest"];
        responses: {
          "200": components["schemas"]["OkResponse"];
          "400": components["schemas"]["ErrorBody"];
          "409": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/now-playing/video/offer": {
      post: {
        responses: {
          "200": components["schemas"]["BrowserVideoOfferResponse"];
          "409": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/now-playing/video/stream": {
      get: {
        responses: {
          "200": unknown;
          "404": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/now-playing/video/viewers/{viewer_id}": {
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/overview": {
      get: {
        responses: {
          "200": components["schemas"]["OverviewResponse"];
        };
      };
  };
  "/api/playback/pause": {
      post: {
        responses: {
          "200": components["schemas"]["PausedResponse"];
        };
      };
  };
  "/api/playback/play": {
      post: {
        requestBody: components["schemas"]["PlaySoundRequest"];
        responses: {
          "200": components["schemas"]["PlaybackItem"];
          "404": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/playback/previous": {
      post: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/playback/queue": {
      get: {
        responses: {
          "200": unknown[];
        };
      };
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/playback/queue/{id}": {
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/playback/repeat": {
      post: {
        responses: {
          "200": components["schemas"]["RepeatResponse"];
        };
      };
  };
  "/api/playback/resume": {
      post: {
        responses: {
          "200": components["schemas"]["PausedResponse"];
        };
      };
  };
  "/api/playback/seek": {
      post: {
        requestBody: components["schemas"]["SeekRequest"];
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/playback/shuffle": {
      post: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/playback/skip": {
      post: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/playback/status": {
      get: {
        responses: {
          "200": components["schemas"]["PlaybackStatus"];
        };
      };
  };
  "/api/playback/stop": {
      post: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/playback/volume": {
      post: {
        requestBody: components["schemas"]["VolumeRequest"];
        responses: {
          "200": components["schemas"]["VolumeResponse"];
        };
      };
  };
  "/api/queue": {
      get: {
        responses: {
          "200": components["schemas"]["PaginatedResponse_Value"];
        };
      };
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/queue/reorder": {
      patch: {
        requestBody: components["schemas"]["ReorderQueueRequest"];
        responses: {
          "200": components["schemas"]["OkResponse"];
          "409": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/queue/shuffle": {
      post: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/queue/{id}": {
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/ready": {
      get: {
        responses: {
          "200": components["schemas"]["ReadyResponse"];
        };
      };
  };
  "/api/settings": {
      get: {
        responses: {
          "200": components["schemas"]["SettingsSnapshot"];
        };
      };
      patch: {
        requestBody: components["schemas"]["SettingsPatchRequest"];
        responses: {
          "200": components["schemas"]["SettingsSnapshot"];
          "400": components["schemas"]["ErrorBody"];
          "403": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/sounds": {
      get: {
        responses: {
          "200": components["schemas"]["Sound"][];
        };
      };
      post: {
        responses: {
          "200": components["schemas"]["Sound"];
          "400": components["schemas"]["ErrorBody"];
          "413": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/sounds/{id}": {
      get: {
        responses: {
          "200": components["schemas"]["Sound"];
          "404": components["schemas"]["ErrorBody"];
        };
      };
      patch: {
        requestBody: components["schemas"]["UpdateSoundRequest"];
        responses: {
          "200": components["schemas"]["Sound"] | null;
        };
      };
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
          "404": components["schemas"]["ErrorBody"];
          "409": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/sounds/{id}/stream": {
      get: {
        responses: {
          "200": unknown;
          "404": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/teamspeak/channels": {
      get: {
        responses: {
          "200": components["schemas"]["TsChannel"][];
        };
      };
  };
  "/api/teamspeak/users": {
      get: {
        responses: {
          "200": components["schemas"]["TsUser"][];
        };
      };
  };
  "/api/videos": {
      get: {
        responses: {
          "200": components["schemas"]["PaginatedResponse_VideoItem"];
        };
      };
  };
  "/api/videos/history": {
      get: {
        responses: {
          "200": components["schemas"]["PaginatedResponse_VideoHistoryItem"];
        };
      };
  };
  "/api/videos/player": {
      get: {
        responses: {
          "200": components["schemas"]["VideoPlaybackStatus"];
        };
      };
  };
  "/api/videos/player/next": {
      post: {
        responses: {
          "200": components["schemas"]["VideoPlaybackStatus"];
        };
      };
  };
  "/api/videos/player/pause": {
      post: {
        responses: {
          "200": components["schemas"]["VideoPlaybackStatus"];
        };
      };
  };
  "/api/videos/player/play": {
      post: {
        requestBody: components["schemas"]["PlayVideoRequest"];
        responses: {
          "200": components["schemas"]["VideoPlaybackStatus"];
        };
      };
  };
  "/api/videos/player/previous": {
      post: {
        responses: {
          "200": components["schemas"]["VideoPlaybackStatus"];
        };
      };
  };
  "/api/videos/player/repeat": {
      post: {
        requestBody: components["schemas"]["VideoRepeatRequest"];
        responses: {
          "200": components["schemas"]["VideoPlaybackStatus"];
        };
      };
  };
  "/api/videos/player/resume": {
      post: {
        responses: {
          "200": components["schemas"]["VideoPlaybackStatus"];
        };
      };
  };
  "/api/videos/player/seek": {
      post: {
        requestBody: components["schemas"]["VideoSeekRequest"];
        responses: {
          "200": components["schemas"]["VideoPlaybackStatus"];
        };
      };
  };
  "/api/videos/player/shuffle": {
      post: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/videos/player/stop": {
      post: {
        responses: {
          "200": components["schemas"]["VideoPlaybackStatus"];
        };
      };
  };
  "/api/videos/player/volume": {
      post: {
        requestBody: components["schemas"]["VideoVolumeRequest"];
        responses: {
          "200": components["schemas"]["VideoPlaybackStatus"];
        };
      };
  };
  "/api/videos/queue": {
      get: {
        responses: {
          "200": components["schemas"]["PaginatedResponse_Value"];
        };
      };
      post: {
        requestBody: components["schemas"]["PlayVideoRequest"];
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/videos/queue/reorder": {
      patch: {
        requestBody: components["schemas"]["VideoReorderRequest"];
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/videos/queue/{id}": {
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/videos/search": {
      get: {
        responses: {
          "200": components["schemas"]["PaginatedResponse_VideoItem"];
        };
      };
  };
  "/api/videos/torrent/resolutions/{id}/files": {
      get: {
        responses: {
          "200": components["schemas"]["PaginatedResponse_TorrentFileEntry"];
        };
      };
  };
  "/api/videos/torrent/resolve": {
      post: {
        requestBody: components["schemas"]["TorrentResolveRequest"];
        responses: {
          "200": components["schemas"]["TorrentResolutionResponse"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/videos/upload": {
      post: {
        responses: {
          "200": components["schemas"]["VideoItem"];
          "400": components["schemas"]["ErrorBody"];
          "413": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/videos/{id}": {
      get: {
        responses: {
          "200": components["schemas"]["VideoItem"];
        };
      };
      patch: {
        requestBody: components["schemas"]["UpdateVideoRequest"];
        responses: {
          "200": components["schemas"]["VideoItem"];
        };
      };
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/videos/{id}/thumbnail": {
      get: {
        responses: {
          "200": unknown;
        };
      };
  };
  "/api/voice-triggers": {
      get: {
        responses: {
          "200": components["schemas"]["VoiceTrigger"][];
        };
      };
      post: {
        requestBody: components["schemas"]["VoiceTriggerInput"];
        responses: {
          "200": components["schemas"]["VoiceTrigger"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/engine/kws/test": {
      post: {
        requestBody: components["schemas"]["StandaloneKwsTestRequest"];
        responses: {
          "200": components["schemas"]["StandaloneKwsTestResponse"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/engine/models/summary": {
      get: {
        responses: {
          "200": components["schemas"]["ModelStorageSummary"];
        };
      };
  };
  "/api/voice-triggers/engine/models/switch": {
      post: {
        requestBody: components["schemas"]["SwitchVoiceModelRequest"];
        responses: {
          "200": components["schemas"]["ManagedModelRecord"];
          "503": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/engine/providers": {
      get: {
        responses: {
          "200": components["schemas"]["VoiceProviderDiagnosticHealth"][];
        };
      };
  };
  "/api/voice-triggers/engine/providers/{category}/{provider_id}/config": {
      get: {
        responses: {
          "200": components["schemas"]["VoiceProviderConfigResponse"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
      put: {
        requestBody: components["schemas"]["UpdateVoiceProviderConfigRequest"];
        responses: {
          "200": components["schemas"]["VoiceProviderConfigResponse"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/engine/sessions": {
      get: {
        responses: {
          "200": components["schemas"]["VoiceSessionSnapshot"][];
        };
      };
  };
  "/api/voice-triggers/engine/stt/transcribe": {
      post: {
        requestBody: components["schemas"]["StandaloneSttRequest"];
        responses: {
          "200": components["schemas"]["StandaloneSttResponse"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/engine/tts/synthesize": {
      post: {
        requestBody: components["schemas"]["StandaloneTtsRequest"];
        responses: {
          "200": components["schemas"]["StandaloneTtsResponse"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/history": {
      get: {
        responses: {
          "200": components["schemas"]["PaginatedResponse_VoiceHistoryEntry"];
        };
      };
  };
  "/api/voice-triggers/models": {
      get: {
        responses: {
          "200": components["schemas"]["VoiceModelInfo"][];
        };
      };
  };
  "/api/voice-triggers/models/cancel": {
      post: {
        requestBody: components["schemas"]["CancelVoiceModelRequest"];
        responses: {
          "200": components["schemas"]["OkResponse"];
        };
      };
  };
  "/api/voice-triggers/models/import-kws": {
      post: {
        requestBody: components["schemas"]["ImportKwsModelRequest"];
        responses: {
          "200": components["schemas"]["VoiceModelInfo"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/models/install": {
      post: {
        requestBody: components["schemas"]["InstallVoiceModelRequest"];
        responses: {
          "200": components["schemas"]["VoiceModelDownloadProgress"];
          "400": components["schemas"]["ErrorBody"];
          "404": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/models/install-external": {
      post: {
        requestBody: components["schemas"]["InstallExternalVoiceModelRequest"];
        responses: {
          "200": components["schemas"]["VoiceModelDownloadProgress"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/models/{provider}/{id}": {
      get: {
        responses: {
          "200": unknown;
          "400": components["schemas"]["ErrorBody"];
          "404": components["schemas"]["ErrorBody"];
        };
      };
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
          "400": components["schemas"]["ErrorBody"];
          "404": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/providers": {
      get: {
        responses: {
          "200": components["schemas"]["VoiceProvider"][];
        };
      };
  };
  "/api/voice-triggers/settings": {
      get: {
        responses: {
          "200": components["schemas"]["VoiceSettings"];
        };
      };
      patch: {
        requestBody: components["schemas"]["VoiceSettings"];
        responses: {
          "200": components["schemas"]["VoiceSettings"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/simulate": {
      post: {
        requestBody: components["schemas"]["SimulateVoiceRequest"];
        responses: {
          "200": components["schemas"]["VoiceSimulationResult"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/status": {
      get: {
        responses: {
          "200": components["schemas"]["VoiceRecognitionStatus"];
        };
      };
  };
  "/api/voice-triggers/templates": {
      get: {
        responses: {
          "200": components["schemas"]["ActionTemplateSpec"][];
        };
      };
  };
  "/api/voice-triggers/tts/preview": {
      post: {
        requestBody: components["schemas"]["PreviewTtsTemplateRequest"];
        responses: {
          "200": components["schemas"]["PreviewTtsTemplateResponse"];
          "400": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/{id}": {
      patch: {
        requestBody: components["schemas"]["UpdateVoiceTriggerBody"];
        responses: {
          "200": components["schemas"]["VoiceTrigger"];
          "400": components["schemas"]["ErrorBody"];
          "404": components["schemas"]["ErrorBody"];
        };
      };
      delete: {
        responses: {
          "200": components["schemas"]["OkResponse"];
          "404": components["schemas"]["ErrorBody"];
        };
      };
  };
  "/api/voice-triggers/{id}/duplicate": {
      post: {
        responses: {
          "200": components["schemas"]["VoiceTrigger"];
          "404": components["schemas"]["ErrorBody"];
        };
      };
  };
}

export type Schema<K extends keyof components["schemas"]> = components["schemas"][K];
export type ApiMethod = "get" | "post" | "put" | "patch" | "delete";
export type ApiPath = keyof paths;

export type ApiResponse<P extends ApiPath, M extends ApiMethod> = paths[P] extends Record<
  M,
  { responses: infer R }
>
  ? R extends { "200": infer T }
    ? T
    : R extends { "201": infer T }
      ? T
      : unknown
  : never;

export type ApiRequestBody<P extends ApiPath, M extends ApiMethod> = paths[P] extends Record<
  M,
  { requestBody: infer B }
>
  ? B
  : undefined;
