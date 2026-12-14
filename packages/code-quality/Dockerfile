FROM sonarqube:26.12.0.136340-community

ADD --checksum=sha256:2a90db3515e4a168d59d40b13af49d2a7969c57cceb4a0c69423406ea9bd8e75 \
    --chown=sonarqube:root \
    --chmod=644 \
    https://github.com/SonarQubeCommunity/sonar-rust/releases/download/1.8.1.3395/sonar-rust-plugin-1.8.1.3395.jar \
    /opt/sonarqube/extensions/plugins/sonar-rust-plugin-1.8.1.3395.jar

ADD --checksum=sha256:b64327bf680a9fe4a04bb04f13ecbe679f4611c6908ec9eb0df027229d183a8a \
    --chown=sonarqube:root \
    --chmod=644 \
    https://github.com/SonarOpenCommunity/sonar-cxx/releases/download/cxx-2.3.1/sonar-cxx-plugin-2.3.1.1656.jar \
    /opt/sonarqube/extensions/plugins/sonar-cxx-plugin-2.3.1.1656.jar