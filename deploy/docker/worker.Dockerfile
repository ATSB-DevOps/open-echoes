# syntax=docker/dockerfile:1
FROM python:3.13-slim-trixie@sha256:8ecf205d1da0963036b80808e1d91b2a92c6eb305ecf9e663b5b4934e33d0f1f
COPY workers/apt-packages.txt /tmp/apt-packages.txt
RUN apt-get update \
    && grep -Ev '^[[:space:]]*(#|$)' /tmp/apt-packages.txt | xargs apt-get install -y --no-install-recommends \
    && rm -rf /var/lib/apt/lists/*
RUN pip install --no-cache-dir uv==0.14.0 && useradd --system --uid 10002 --create-home echoes && install -d -o echoes -g echoes -m 0700 /work
WORKDIR /app
COPY workers/ ./
RUN uv sync --frozen --no-dev --no-cache
ENV PATH=/app/.venv/bin:$PATH PYTHONUNBUFFERED=1 PYTHONDONTWRITEBYTECODE=1 ECHOES_WORK_DIR=/work
USER echoes
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s \
  CMD ["python","-c","import os,time,sys; sys.exit(time.time()-os.path.getmtime(os.environ['ECHOES_WORK_DIR']+'/alive-'+(os.environ.get('ECHOES_WORKER_ID') or os.uname().nodename))>120)"]
CMD ["python","-m","echoes_worker"]
