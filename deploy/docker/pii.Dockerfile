# syntax=docker/dockerfile:1
FROM python:3.13-slim-trixie@sha256:8ecf205d1da0963036b80808e1d91b2a92c6eb305ecf9e663b5b4934e33d0f1f
WORKDIR /app
COPY pii/pyproject.toml pii/uv.lock ./
RUN pip install --no-cache-dir uv==0.14.0 && uv sync --frozen --no-dev --no-cache
COPY pii/prepare.sh pii/SHA256SUMS pii/finder.py pii/server.py workers/echoes_worker/spelled.py ./
RUN --mount=from=models,target=/models,readonly sh prepare.sh /models /model
ENV PATH=/app/.venv/bin:$PATH PYTHONDONTWRITEBYTECODE=1 OMP_NUM_THREADS=4 HF_HUB_OFFLINE=1 TRANSFORMERS_OFFLINE=1 PII_BIND=0.0.0.0
USER 10003
HEALTHCHECK --interval=20s --start-period=90s CMD ["python","-c","import urllib.request; urllib.request.urlopen('http://127.0.0.1:8402/readyz',timeout=3)"]
CMD ["python","server.py"]
