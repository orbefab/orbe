"""What `esp32s3_psram` accepts and what it refuses."""

from esp32s3_psram import (
    EXPECTED_SUM,
    PSRAM_BYTES,
    check_console,
    check_diagnostics,
    check_manifest,
    compare,
    lines,
)


def raises(fn) -> bool:
    try:
        fn()
    except ValueError:
        return True
    return False


def console(
    *,
    init_ok: int = 1,
    size: int = PSRAM_BYTES,
    errors: int = 0,
    sram_seq: int = 32776,
    sram_rand: int = 57352,
    psram_hit: int = 32776,
    psram_seq: int = 368392,
    psram_rand: int = 477388,
    psram_wr: int = 481727,
    checksum: int = EXPECTED_SUM,
    dcache: int = 0x00000009,
    smem_ddr: int = 0x00003023,
    done: bool = True,
) -> str:
    body = [
        "boot log",
        f"init {init_ok} size {size}",
        f"heap spiram_total {size} spiram_free 8386308 spiram_largest 8257536 internal_free 376136",
        f"pattern bytes 8257536 pages 2016 errors {errors}",
        (
            f"timing sram_seq {sram_seq} sram_rand {sram_rand} psram_hit {psram_hit} "
            f"psram_seq {psram_seq} psram_rand {psram_rand} psram_wr {psram_wr} sum {checksum:08x}"
        ),
        (
            f"regs dcache {dcache:08x} core_clk 00000002 sram_clk 00010001 "
            f"sctrl 01f7c479 smem_ac 0400b18f smem_cali 0000000b smem_ddr {smem_ddr:08x}"
        ),
    ]
    if done:
        body.append("PSRAM DONE")
    return "\n".join(body) + "\n"


def test_valid_console_and_refusals() -> None:
    good = console()
    assert not raises(lambda: check_console(good))
    assert raises(lambda: check_console(console(init_ok=0)))
    assert raises(lambda: check_console(console(size=4 * 1024 * 1024)))
    assert raises(lambda: check_console(console(errors=1)))
    assert raises(lambda: check_console(console(checksum=0x12345678)))
    # Zero-cost PSRAM (no miss cycles) must fail.
    assert raises(lambda: check_console(console(psram_seq=32776 * 4)))
    assert raises(lambda: check_console(console(psram_rand=57352)))
    assert raises(lambda: check_console(console(psram_wr=368392)))
    assert raises(lambda: check_console(console(dcache=0)))
    assert raises(lambda: check_console(console(smem_ddr=0)))
    assert raises(lambda: check_console(console(done=False)))


def test_board_comparison_diagnostics_manifest_and_serial() -> None:
    good = console()
    near_board = console(psram_seq=400000, psram_rand=500000, psram_wr=520000)
    assert not raises(lambda: compare(good, near_board))
    far_board = console(psram_seq=800000)
    assert raises(lambda: compare(good, far_board))
    diff_reg = console(smem_ddr=0x00003021)
    assert raises(lambda: compare(good, diff_reg))

    assert raises(lambda: check_diagnostics([{"code": "chip.unsupported_setting", "severity": "error"}]))
    assert not raises(lambda: check_diagnostics([]))

    part = {
        "kind": "esp32s3",
        "rom": {"sha256": "r", "bytes": 1},
        "firmware": {"flash": [{"offset": 32768, "sha256": "f", "bytes": 2}]},
    }
    listed = {
        "blobs": [
            {"role": "rom", "sha256": "r", "bytes": 1},
            {"role": "flash", "sha256": "f", "bytes": 2, "offset": 32768},
        ]
    }
    assert not raises(lambda: check_manifest(listed, {"parts": [part]}))
    assert lines("t_ps,part,usart,byte\n1,u1,UART0,65\n2,u1,USB_SERIAL_JTAG,66\n") == "B"
    assert raises(lambda: lines("t_ps,part,usart,byte\n1,u1,SPI2,66\n"))
