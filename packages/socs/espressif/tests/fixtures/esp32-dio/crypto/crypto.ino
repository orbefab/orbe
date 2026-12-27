// Runs the chip's SHA, AES and big-number engines through Mbed TLS on fixed inputs, and looks at
// the random number generator.
#include <esp_random.h>
#include <esp_rom_crc.h>
#include <mbedtls/aes.h>
#include <mbedtls/bignum.h>
#include <mbedtls/gcm.h>
#include <mbedtls/md.h>

uint8_t data[1000], out[1000], back[1000], key[32], iv[16];

void print(const char *name, const uint8_t *bytes, size_t length) {
  Serial.printf("%s ", name);
  for (size_t i = 0; i < length; i++) Serial.printf("%02x", bytes[i]);
  Serial.println();
}

void hash(const char *name, mbedtls_md_type_t type) {
  uint8_t digest[64];
  const mbedtls_md_info_t *info = mbedtls_md_info_from_type(type);
  for (size_t length : {0, 3, 64, 111, 1000}) {
    mbedtls_md(info, data, length, digest);
    print(name, digest, mbedtls_md_get_size(info));
  }
  // Two hashes in turns, which makes the driver save and restore the engine.
  mbedtls_md_context_t a, b;
  mbedtls_md_init(&a); mbedtls_md_init(&b);
  mbedtls_md_setup(&a, info, 1); mbedtls_md_setup(&b, info, 1);
  mbedtls_md_hmac_starts(&a, key, 32); mbedtls_md_hmac_starts(&b, key, 16);
  for (int i = 0; i < 10; i++) {
    mbedtls_md_hmac_update(&a, data + i * 100, 100);
    mbedtls_md_hmac_update(&b, data + i * 50, 50);
  }
  mbedtls_md_hmac_finish(&a, digest);
  print("  hmac", digest, mbedtls_md_get_size(info));
  mbedtls_md_hmac_finish(&b, digest);
  print("  hmac", digest, mbedtls_md_get_size(info));
  mbedtls_md_free(&a); mbedtls_md_free(&b);
}

void aes(int bits) {
  mbedtls_aes_context c;
  mbedtls_aes_init(&c);
  char name[24];
  size_t offset = 0;
  uint8_t stream[16];
  mbedtls_aes_setkey_enc(&c, key, bits);
  snprintf(name, sizeof name, "aes-%d-ecb", bits);
  mbedtls_aes_crypt_ecb(&c, MBEDTLS_AES_ENCRYPT, data, out);
  print(name, out, 16);
  snprintf(name, sizeof name, "aes-%d-ctr", bits);
  memset(iv, 0xff, 16);
  mbedtls_aes_crypt_ctr(&c, 99, &offset, iv, stream, data, out);
  print(name, out + 83, 16);
  snprintf(name, sizeof name, "aes-%d-cbc", bits);
  memset(iv, 7, 16);
  mbedtls_aes_crypt_cbc(&c, MBEDTLS_AES_ENCRYPT, 992, iv, data, out);
  print(name, out + 976, 16);
  mbedtls_aes_setkey_dec(&c, key, bits);
  memset(iv, 7, 16);
  mbedtls_aes_crypt_cbc(&c, MBEDTLS_AES_DECRYPT, 992, iv, out, back);
  Serial.println(memcmp(data, back, 992) ? "  differs" : "  decrypts");
  mbedtls_aes_free(&c);
  mbedtls_gcm_context g;
  mbedtls_gcm_init(&g);
  mbedtls_gcm_setkey(&g, MBEDTLS_CIPHER_ID_AES, key, bits);
  uint8_t tag[16];
  mbedtls_gcm_crypt_and_tag(&g, MBEDTLS_GCM_ENCRYPT, 500, iv, 12, data, 20, data, out, 16, tag);
  snprintf(name, sizeof name, "aes-%d-gcm", bits);
  print(name, tag, 16);
  mbedtls_gcm_free(&g);
}

void bignum(size_t bytes) {
  mbedtls_mpi a, b, n, r;
  mbedtls_mpi_init(&a); mbedtls_mpi_init(&b); mbedtls_mpi_init(&n); mbedtls_mpi_init(&r);
  mbedtls_mpi_read_binary(&a, data + 1, bytes);
  mbedtls_mpi_read_binary(&b, data + 300, bytes);
  mbedtls_mpi_read_binary(&n, data + 600, bytes);
  mbedtls_mpi_set_bit(&n, bytes * 8 - 1, 1);
  mbedtls_mpi_set_bit(&n, 0, 1);
  char name[24];
  snprintf(name, sizeof name, "mul %u", bytes * 8);
  mbedtls_mpi_mul_mpi(&r, &a, &b);
  mbedtls_mpi_write_binary(&r, out, bytes * 2);
  print(name, out + bytes - 16, 32);
  snprintf(name, sizeof name, "exp %u", bytes * 8);
  mbedtls_mpi_lset(&b, 65537);
  mbedtls_mpi_exp_mod(&r, &a, &b, &n, NULL);
  mbedtls_mpi_write_binary(&r, out, bytes);
  print(name, out, 32);
  mbedtls_mpi_free(&a); mbedtls_mpi_free(&b); mbedtls_mpi_free(&n); mbedtls_mpi_free(&r);
}

void setup() {
  Serial.begin(115200);
  uint32_t x = 2463534242u;
  for (size_t i = 0; i < sizeof data; i++) { x ^= x << 13; x ^= x >> 17; x ^= x << 5; data[i] = x >> 11; }
  memcpy(key, data + 500, 32);
  Serial.printf("crc32 %08lx crc16 %04x\n", (unsigned long)esp_rom_crc32_le(0, data, 1000), esp_rom_crc16_le(0, data, 1000));
  hash("md5", MBEDTLS_MD_MD5);
  hash("sha1", MBEDTLS_MD_SHA1);
  hash("sha224", MBEDTLS_MD_SHA224);
  hash("sha256", MBEDTLS_MD_SHA256);
  hash("sha384", MBEDTLS_MD_SHA384);
  hash("sha512", MBEDTLS_MD_SHA512);
  for (int bits : {128, 192, 256}) aes(bits);
  for (size_t bytes : {32, 64, 128, 256}) bignum(bytes);
  uint32_t ones = 0, same = 0, last = esp_random();
  for (int i = 0; i < 1000; i++) {
    uint32_t r = esp_random();
    ones += __builtin_popcount(r);
    same += r == last;
    last = r;
  }
  Serial.printf("random: %s ones, %lu repeats\n", ones > 15000 && ones < 17000 ? "about half" : "too many or few", (unsigned long)same);
  Serial.println("done");
}

void loop() {
  delay(1000);
}
