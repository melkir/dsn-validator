FROM eclipse-temurin:8-jdk AS unpack
ARG RELEASE
COPY .cache/dsn-${RELEASE}.zip /tmp/dsn.zip
WORKDIR /opt/dsn
RUN jar xf /tmp/dsn.zip

FROM eclipse-temurin:8-jre
WORKDIR /opt/dsn
COPY --from=unpack /opt/dsn/ ./
ENTRYPOINT ["java","-Dosgi.arch=x86_64","-Djava.awt.headless=true","-Dfr.cnav.autocontrole.defaultnorm.id=n4ds.dsn.p03v01.all","-Dlog4j.configurationFile=/opt/dsn/log4j2_dsnval.xml","-jar","plugins/org.eclipse.equinox.launcher_1.5.400.v20190515-0925.jar","-application","fr.cnav.autocontrole.headless.validate","--noCheckUpdate"]
