import numpy as np


def main() -> None:
    a = np.zeros((4, 512), dtype=np.float32)
    b = np.zeros((256, 128), dtype=np.float32)
    c = a @ b
    print(c.shape)


if __name__ == "__main__":
    main()
