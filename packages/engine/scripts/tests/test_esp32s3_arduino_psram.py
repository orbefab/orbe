"""What `esp32s3_arduino_psram` accepts and what it refuses."""

from esp32s3_arduino_psram import check_console
from esp32s3_psram import PSRAM_BYTES


def raises(fn) -> bool:
    try:
        fn()
    except ValueError:
        return True
    return False


def console(
    *,
    found: int = 1,
    size: int = PSRAM_BYTES,
    free: int = 8386096,
    alloc_bytes: int = 65536,
    errors: int = 0,
    done: bool = True,
) -> str:
    body = [
        "E (10) boot",
        f"psramFound {found} size {size} free {free}",
        f"alloc_check bytes {alloc_bytes} errors {errors}",
    ]
    if done:
        body.append("ARDUINO PSRAM DONE")
    return "\n".join(body) + "\n"


def test_arduino_psram_console_checks() -> None:
    assert not raises(lambda: check_console(console()))
    assert raises(lambda: check_console(console(found=0)))
    assert raises(lambda: check_console(console(size=0)))
    assert raises(lambda: check_console(console(free=1000)))
    assert raises(lambda: check_console(console(alloc_bytes=4096)))
    assert raises(lambda: check_console(console(errors=1)))
    assert raises(lambda: check_console(console(done=False)))
