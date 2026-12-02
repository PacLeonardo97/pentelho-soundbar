# Benchmarks

## Hardware Capabilities Registry

O startup registra `elapsed_ms` da detecção. Cada processo tem timeout de cinco segundos e limite de 1 MiB por stream. A concorrência de sondagens é um processo; encoders recebem limite de threads e filtros, além de parâmetros específicos para pools x265/SVT-AV1. A latência total depende do FFmpeg instalado e do número de recursos compilados.

Startups com snapshot completo não executam detectores. Consultas de runtime usam o snapshot imutável em memória. Não foram medidos ganhos de throughput nem consumo de GPU; não há alegação de benchmark de hardware. Medições no Raspberry Pi/Linux e Windows ainda precisam ser realizadas nesses ambientes.

## Rustls e handshake WebRTC

A seleção do provedor é feita na inicialização; chamadas posteriores consultam o provedor instalado e não o substituem. Não foram medidos ganhos de desempenho criptográfico. O teste de regressão usa somente peers locais e não depende de FFmpeg ou serviços externos.
