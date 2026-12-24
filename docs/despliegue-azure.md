# Desplegar RUC Perú en Azure

En una VM Linux, Docker Compose levanta la API. Un disco de datos administrado conserva el padrón importado y el token. Los comandos se ejecutan desde la raíz del proyecto en la VM.

## Preparar la máquina y el disco

1. Crea una VM Ubuntu con 1 GiB de memoria o más y acceso por SSH. Instala Docker Engine con el complemento Compose y clona el proyecto. La API necesita salida HTTPS hacia `sunat.gob.pe` y `datosabiertos.gob.pe`. [Crear una VM Linux en Azure](https://learn.microsoft.com/es-es/azure/virtual-machines/linux/quick-create-portal) · [Instalar Docker en Ubuntu](https://docs.docker.com/engine/install/ubuntu/)
2. Conecta un disco de datos administrado de 8 GiB o más, móntalo en `/srv/ruc-peru` y configura su montaje por UUID en `/etc/fstab` para que persista tras un reinicio. El padrón importado ocupa 1,8 GB. Durante una actualización conviven dos versiones y los archivos descargados, unos 4,3 GB. [Montar un disco administrado](https://learn.microsoft.com/es-es/azure/virtual-machines/linux/disks-format-mount-data-disks-linux)
3. Comprueba el montaje y crea el directorio de datos. El identificador `65532` es el del usuario sin privilegios de la imagen.

```sh
mountpoint /srv/ruc-peru && df -h /srv/ruc-peru
sudo install -d -o 65532 -g 65532 -m 700 /srv/ruc-peru/padron
```

Compilar la imagen necesita más memoria que ejecutarla. Si la VM es pequeña, constrúyela en otro equipo o en tu integración continua y publícala en un registro.

## Conectar el almacenamiento y arrancar

Crea `compose.override.yaml` junto a `compose.yaml`. Compose combina ambos archivos.

```yaml
services:
  api:
    volumes:
      - type: bind
        source: /srv/ruc-peru/padron
        target: /data
        bind:
          create_host_path: false
```

```sh
test -e .env || (umask 077 && cp .env.example .env)
docker compose config --quiet
docker compose up -d --build --wait
```

En `.env`, conserva `API_BIND=127.0.0.1`. Puedes dejar `API_TOKEN` vacío para que la API genere uno o configurar el de tus clientes.

Para desplegar una versión posterior, trae los cambios y repite `docker compose up -d --build --wait`. El padrón importado se conserva.

## Comprobar la primera carga

```sh
curl -i http://127.0.0.1:8080/health/live
curl -i http://127.0.0.1:8080/health/ready
```

`/health/live` devuelve `200` en cuanto el proceso atiende peticiones. `/health/ready` devuelve `503` durante la primera importación, que puedes seguir con `docker compose logs -f api`. Cuando devuelva `200`, prueba la [consulta del README](../README.md#primera-consulta).

## Dar acceso por HTTPS

Configura un nombre DNS y un proxy inverso en la misma VM. El proxy debe presentar un certificado TLS válido, reenviar las peticiones a `http://127.0.0.1:8080` y conservar el encabezado `Authorization`. Aplica ahí también el límite de peticiones por cliente. En el grupo de seguridad de red de Azure, permite TCP 443 desde la red de los clientes y limita SSH al origen administrativo. El puerto 8080 queda en la interfaz local. [Grupos de seguridad de red en Azure](https://learn.microsoft.com/es-es/azure/virtual-network/network-security-groups-overview)
